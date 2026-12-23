//! Comandos IPC de sesión. Capa fina: traduce peticiones de la UI a `termx-session`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, State};
use termx_profiles::{
    AuthSetting, ProfileStore, Protocol, ProxyKind, ProxySetting, Resolved, SerialSettings,
    TunnelSpec,
};
use termx_session::{LogConfig, NameVars, SessionEvent, SessionOptions, SessionSink};

use super::logging;
use termx_ssh::known_hosts::TofuVerifier;
use termx_ssh::{AuthHooks, HostKeyPolicy, ProxyAuth, ProxyConfig, SshAuth, SshConfig};
use termx_telnet::{Login, TelnetConfig};
use termx_vault::{Secret, Vault};

use super::auth_prompt::UiAuth;
use super::error::CmdError;
use super::host_key::UiPrompt;
use super::tunnels::{TunnelInfo, open_profile_tunnels};
use crate::state::{AppState, LiveSession, SessionId};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AuthRequest {
    Password {
        password: String,
    },
    Key {
        path: String,
        passphrase: Option<String>,
    },
    /// Llaves del agente SSH del sistema.
    Agent,
}

/// Qué abrir: conexión rápida (formulario o línea de comando), un perfil guardado del
/// árbol o la terminal local.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TargetRequest {
    #[serde(rename_all = "camelCase")]
    Quick {
        #[serde(default)]
        protocol: Protocol,
        #[serde(default)]
        host: String,
        #[serde(default)]
        port: u16,
        #[serde(default)]
        user: String,
        /// SSH: obligatoria. Telnet: si viene, se usa para el login automático.
        auth: Option<AuthRequest>,
        #[serde(default)]
        legacy: bool,
        #[serde(default)]
        log: bool,
        /// Sesión guardada que hace de bastión (con su propia cadena).
        jump_id: Option<String>,
        serial: Option<SerialSettings>,
    },
    /// `username` y `password` solo si la UI tuvo que preguntarlos (`needsUsername`,
    /// `needsPassword`).
    #[serde(rename_all = "camelCase")]
    Profile {
        id: String,
        username: Option<String>,
        password: Option<String>,
    },
    /// Shell del propio equipo. `shell`: id de [`local_shells`]; `None` = la predeterminada.
    Local { shell: Option<String> },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub target: TargetRequest,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedSession {
    pub id: SessionId,
    /// `ssh`, `telnet` o `serial`.
    pub protocol: &'static str,
    pub banner: String,
    pub jumps: usize,
    pub host_fingerprint: Option<String>,
    pub log_path: Option<String>,
    pub log_error: Option<String>,
    /// Túneles del perfil ya abiertos.
    pub tunnels: Vec<TunnelInfo>,
    /// Túneles del perfil que no se pudieron abrir (la sesión sigue).
    pub tunnel_errors: Vec<super::tunnels::TunnelError>,
}

/// Lleva la salida a la UI: bytes crudos (ArrayBuffer en JS) y eventos en JSON.
struct ChannelSink {
    data: Channel<InvokeResponseBody>,
    events: Channel<SessionEvent>,
}

impl SessionSink for ChannelSink {
    fn data(&mut self, batch: Vec<u8>) {
        let _ = self.data.send(InvokeResponseBody::Raw(batch));
    }

    fn event(&mut self, event: SessionEvent) {
        let _ = self.events.send(event);
    }
}

/// Todo lo necesario para abrir la sesión, ya resuelto.
struct Plan {
    target: termx_session::Target,
    opts: SessionOptions,
    tunnels: Vec<TunnelSpec>,
    /// Cómo nombrar el log si se enciende con la sesión abierta (botón Log).
    log_recipe: Option<LogRecipe>,
}

/// Lo necesario para abrir un log a mitad de sesión: la plantilla se evalúa en ese
/// momento (fecha y hora de inicio del log, no de la conexión).
#[derive(Debug, Clone)]
pub struct LogRecipe {
    pub cfg: LogConfig,
    pub default_dir: PathBuf,
    pub vars: NameVars,
}

impl LogRecipe {
    pub fn options(&self) -> Result<termx_session::LogOptions, CmdError> {
        let cfg = LogConfig {
            enabled: true,
            ..self.cfg.clone()
        };
        logging::log_options(&cfg, &self.vars, &self.default_dir)?
            .ok_or_else(|| CmdError::internal("log sin opciones"))
    }
}

fn base_opts(cols: u32, rows: u32) -> SessionOptions {
    SessionOptions {
        cols: cols.max(1),
        rows: rows.max(1),
        flow_control: true,
        ..Default::default()
    }
}

/// Bastiones guardados → configuraciones SSH (cada una con su propia credencial).
/// Un bastión que pide la contraseña al conectar no se puede usar: no hay a quién
/// preguntársela en mitad de la cadena.
fn jump_configs(chain: Vec<Resolved>, vault: Option<&Vault>) -> Result<Vec<SshConfig>, CmdError> {
    chain
        .into_iter()
        .map(|r| {
            let name = r.name.clone();
            ssh_from_resolved(r, vault, None, None).map_err(|e| match e.code {
                "needsPassword" | "needsUsername" => CmdError::new(
                    "jumpNeedsCredential",
                    format!("el bastión «{name}» necesita usuario y credencial guardados"),
                )
                .with_hop(name),
                _ => e.with_hop(name),
            })
        })
        .collect()
}

/// Encadena: los bastiones `jumps` y luego el destino.
fn chain_into(mut cfg: SshConfig, jumps: Vec<SshConfig>) -> SshConfig {
    cfg.jump = jumps;
    cfg
}

/// Los bastiones como un solo `SshConfig` (el último salto, con los anteriores en `jump`),
/// para abrir Telnet a través de ellos.
fn bastion_of(mut jumps: Vec<SshConfig>) -> Option<SshConfig> {
    let last = jumps.pop()?;
    Some(chain_into(last, jumps))
}

fn serial_config(s: &SerialSettings) -> termx_serial::SerialConfig {
    use termx_serial::{FlowControl, Parity};
    termx_serial::SerialConfig {
        port: s.port.trim().to_string(),
        baud_rate: s.baud_rate,
        data_bits: s.data_bits,
        parity: match s.parity.as_str() {
            "odd" => Parity::Odd,
            "even" => Parity::Even,
            _ => Parity::None,
        },
        stop_bits: s.stop_bits,
        flow_control: match s.flow_control.as_str() {
            "software" => FlowControl::Software,
            "hardware" => FlowControl::Hardware,
            _ => FlowControl::None,
        },
    }
}

fn credential<'v>(
    vault: Option<&'v Vault>,
    id: &str,
) -> Result<&'v termx_vault::Credential, CmdError> {
    let vault = vault.ok_or_else(CmdError::vault_locked)?;
    vault.get(id).ok_or_else(|| {
        CmdError::new(
            "credentialMissing",
            "la credencial del perfil ya no existe en la bóveda",
        )
    })
}

/// Perfil resuelto + bóveda → configuración SSH. Los secretos solo pasan por aquí.
fn ssh_from_resolved(
    r: Resolved,
    vault: Option<&Vault>,
    username: Option<String>,
    password: Option<String>,
) -> Result<SshConfig, CmdError> {
    let mut vault_user = None;
    let auth = match &r.auth {
        AuthSetting::Prompt => match password {
            Some(p) => SshAuth::Password(p),
            None => return Err(CmdError::new("needsPassword", "contraseña requerida")),
        },
        AuthSetting::Vault { credential_id } => {
            let c = credential(vault, credential_id)?;
            vault_user = c.username.clone();
            match &c.secret {
                Secret::Password { password } => SshAuth::Password(password.to_string()),
                Secret::PrivateKey {
                    pem,
                    passphrase,
                    certificate,
                } => SshAuth::PrivateKeyPem {
                    certificate: certificate.clone(),
                    pem: pem.to_string(),
                    passphrase: passphrase.as_ref().map(|p| p.to_string()),
                },
            }
        }
        AuthSetting::KeyFile {
            path,
            passphrase_credential_id,
            certificate_path,
        } => {
            let passphrase = match passphrase_credential_id {
                Some(id) => match &credential(vault, id)?.secret {
                    Secret::Password { password } => Some(password.to_string()),
                    Secret::PrivateKey { .. } => {
                        return Err(CmdError::new(
                            "invalid",
                            "la passphrase debe ser una credencial de tipo contraseña",
                        ));
                    }
                },
                None => None,
            };
            SshAuth::PrivateKey {
                path: expand_home(path),
                passphrase,
                certificate: certificate_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(expand_home),
            }
        }
        AuthSetting::Agent {
            socket,
            fingerprint,
        } => SshAuth::Agent {
            socket: agent_socket(socket.clone()),
            fingerprint: fingerprint.clone().filter(|f| !f.is_empty()),
        },
    };
    let proxy = proxy_config(r.proxy.as_ref(), vault)?;
    let user = r
        .username
        .clone()
        .or(vault_user)
        .or(username)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| CmdError::new("needsUsername", "usuario requerido"))?;
    let mut cfg = SshConfig::new(r.host, r.port, user, auth);
    cfg.legacy_algorithms = r.legacy_algorithms;
    cfg.term = r.term;
    cfg.proxy = proxy;
    cfg.keepalive = (r.keepalive_secs > 0).then(|| Duration::from_secs(r.keepalive_secs.into()));
    Ok(cfg)
}

/// Proxy del perfil + su credencial de la bóveda.
fn proxy_config(
    setting: Option<&ProxySetting>,
    vault: Option<&Vault>,
) -> Result<Option<ProxyConfig>, CmdError> {
    let Some(p) = setting else { return Ok(None) };
    let kind = match p.kind {
        ProxyKind::None => return Ok(None),
        ProxyKind::Http => termx_ssh::ProxyKind::Http,
        ProxyKind::Socks5 => termx_ssh::ProxyKind::Socks5,
    };
    let auth = match p.credential_id.as_deref().filter(|id| !id.is_empty()) {
        None => None,
        Some(id) => {
            let c = credential(vault, id)?;
            match &c.secret {
                Secret::Password { password } => Some(ProxyAuth {
                    username: c.username.clone().unwrap_or_default(),
                    password: password.to_string(),
                }),
                Secret::PrivateKey { .. } => {
                    return Err(CmdError::new(
                        "invalid",
                        "la credencial del proxy debe ser de tipo contraseña",
                    ));
                }
            }
        }
    };
    Ok(Some(ProxyConfig {
        kind,
        host: p.host.trim().into(),
        port: p.port,
        auth,
    }))
}

/// Ruta de otro agente (`~` incluido); vacía = el del sistema.
pub fn agent_socket(socket: Option<String>) -> Option<String> {
    let socket = socket.map(|s| s.trim().to_string())?;
    (!socket.is_empty()).then(|| expand_home(&socket).to_string_lossy().into_owned())
}

/// Telnet desde un perfil: usuario y contraseña, si los hay, para el login automático.
fn telnet_login(
    r: &Resolved,
    vault: Option<&Vault>,
    username: Option<String>,
    password: Option<String>,
) -> Result<Option<Login>, CmdError> {
    let (mut user, mut pass) = (r.username.clone().or(username), password);
    if let AuthSetting::Vault { credential_id } = &r.auth {
        let c = credential(vault, credential_id)?;
        user = user.or(c.username.clone());
        if let Secret::Password { password } = &c.secret {
            pass = Some(password.to_string());
        }
    }
    let login = Login {
        username: user.filter(|u| !u.is_empty()),
        password: pass.filter(|p| !p.is_empty()),
    };
    Ok((login.username.is_some() || login.password.is_some()).then_some(login))
}

/// Perfil resuelto (+ bastiones) + bóveda → plan de conexión.
fn profile_plan(
    r: Resolved,
    chain: Vec<Resolved>,
    vault: Option<&Vault>,
    username: Option<String>,
    password: Option<String>,
    (global_log, default_log_dir): (&LogConfig, PathBuf),
    opts: SessionOptions,
) -> Result<Plan, CmdError> {
    let recipe = LogRecipe {
        cfg: logging::effective(global_log, &r),
        default_dir: default_log_dir,
        vars: logging::profile_vars(&r),
    };
    let log = logging::log_options(&recipe.cfg, &recipe.vars, &recipe.default_dir)?;
    let opts = SessionOptions {
        manual_hint: r.device,
        log,
        ..opts
    };
    let protocol = r.protocol;
    let tunnels = r.tunnels.clone();
    let target = match protocol {
        Protocol::Ssh => {
            let jumps = jump_configs(chain, vault)?;
            termx_session::Target::Ssh(chain_into(
                ssh_from_resolved(r, vault, username, password)?,
                jumps,
            ))
        }
        Protocol::Telnet => {
            let via = bastion_of(jump_configs(chain, vault)?);
            let mut cfg = TelnetConfig::new(r.host.clone(), r.port);
            cfg.term = r.term.clone();
            cfg.login = telnet_login(&r, vault, username, password)?;
            let proxy = proxy_config(r.proxy.as_ref(), vault)?;
            termx_session::Target::Telnet { cfg, via, proxy }
        }
        Protocol::Serial => {
            let s = r.serial.as_ref().ok_or_else(|| {
                CmdError::new("missingSerialPort", "la sesión serie no tiene puerto")
            })?;
            termx_session::Target::Serial(serial_config(s))
        }
    };
    Ok(Plan {
        target,
        opts,
        tunnels: if protocol == Protocol::Ssh {
            tunnels
        } else {
            Vec::new()
        },
        log_recipe: Some(recipe),
    })
}

/// Datos del formulario de conexión rápida.
struct Quick {
    protocol: Protocol,
    host: String,
    port: u16,
    user: String,
    auth: Option<AuthRequest>,
    legacy: bool,
    /// Se pidió log al conectar.
    log: bool,
    /// Ajuste global de logs y carpeta de TermX.
    log_global: (LogConfig, PathBuf),
    jumps: Vec<SshConfig>,
    serial: Option<SerialSettings>,
}

fn quick_plan(q: Quick, opts: SessionOptions) -> Result<Plan, CmdError> {
    let label = match q.protocol {
        Protocol::Serial => q
            .serial
            .as_ref()
            .map(|s| s.port.replace(['/', '\\'], "_"))
            .unwrap_or_default(),
        _ if q.user.is_empty() => q.host.clone(),
        _ => format!("{}@{}", q.user, q.host),
    };
    let vars = NameVars {
        session: label.clone(),
        host: if q.protocol == Protocol::Serial {
            label.clone()
        } else {
            q.host.clone()
        },
        user: q.user.clone(),
        port: (q.protocol != Protocol::Serial && q.port != 0).then_some(q.port),
        protocol: q.protocol.as_str().into(),
        folders: Vec::new(),
    };
    let recipe = LogRecipe {
        cfg: q.log_global.0.clone(),
        default_dir: q.log_global.1.clone(),
        vars,
    };
    let log = if q.log { Some(recipe.options()?) } else { None };
    let opts = SessionOptions { log, ..opts };
    let needs_host = || {
        if q.host.is_empty() {
            Err(CmdError::new("missingHost", "falta el host"))
        } else {
            Ok(())
        }
    };
    let target = match q.protocol {
        Protocol::Ssh => {
            needs_host()?;
            // Desde la línea de comando se puede escribir `ssh 10.0.0.1`: la UI pregunta.
            if q.user.is_empty() {
                return Err(CmdError::new("needsUsername", "usuario requerido"));
            }
            let auth = match q.auth {
                Some(AuthRequest::Password { password }) => SshAuth::Password(password),
                Some(AuthRequest::Key { path, passphrase }) => SshAuth::PrivateKey {
                    path: expand_home(&path),
                    passphrase: passphrase.filter(|p| !p.is_empty()),
                    certificate: None,
                },
                Some(AuthRequest::Agent) => SshAuth::Agent {
                    socket: None,
                    fingerprint: None,
                },
                None => return Err(CmdError::new("needsPassword", "contraseña requerida")),
            };
            let port = if q.port == 0 { 22 } else { q.port };
            let mut cfg = SshConfig::new(q.host, port, q.user, auth);
            cfg.legacy_algorithms = q.legacy;
            termx_session::Target::Ssh(chain_into(cfg, q.jumps))
        }
        Protocol::Telnet => {
            needs_host()?;
            let port = if q.port == 0 { 23 } else { q.port };
            let mut cfg = TelnetConfig::new(q.host, port);
            let password = match q.auth {
                Some(AuthRequest::Password { password }) if !password.is_empty() => Some(password),
                _ => None,
            };
            let username = Some(q.user).filter(|u| !u.is_empty());
            if username.is_some() || password.is_some() {
                cfg.login = Some(Login { username, password });
            }
            termx_session::Target::Telnet {
                cfg,
                via: bastion_of(q.jumps),
                proxy: None,
            }
        }
        Protocol::Serial => {
            let s = q
                .serial
                .filter(|s| !s.port.trim().is_empty())
                .ok_or_else(|| CmdError::new("missingSerialPort", "falta el puerto serie"))?;
            termx_session::Target::Serial(serial_config(&s))
        }
    };
    Ok(Plan {
        target,
        opts,
        tunnels: Vec::new(),
        log_recipe: Some(recipe),
    })
}

fn lock_err<T>(_: T) -> CmdError {
    CmdError::internal("lock envenenado")
}

impl ConnectRequest {
    fn plan(self, state: &AppState) -> Result<Plan, CmdError> {
        let opts = SessionOptions {
            highlight: Some(state.highlight_rules.subscribe()),
            ..base_opts(self.cols, self.rows)
        };
        let global_log = state.logging.read().map_err(lock_err)?.clone();
        let vault = state.vault.lock().map_err(lock_err)?;
        let profiles = state.profiles.lock().map_err(lock_err)?;
        match self.target {
            TargetRequest::Quick {
                protocol,
                host,
                port,
                user,
                auth,
                legacy,
                log,
                jump_id,
                serial,
            } => {
                let jumps = match jump_id.filter(|j| !j.is_empty()) {
                    Some(id) if protocol != Protocol::Serial => {
                        jump_configs(bastion_chain(&profiles, &id)?, vault.as_ref())?
                    }
                    _ => Vec::new(),
                };
                quick_plan(
                    Quick {
                        protocol,
                        host: host.trim().to_string(),
                        port,
                        user: user.trim().to_string(),
                        auth,
                        legacy,
                        log,
                        log_global: (global_log.clone(), state.paths.logs()),
                        jumps,
                        serial,
                    },
                    opts,
                )
            }
            TargetRequest::Local { shell } => Ok(Plan {
                target: termx_session::Target::Local(termx_local::LocalConfig::from_id(
                    shell.as_deref().filter(|s| !s.is_empty()),
                )),
                // Sin resaltado: la salida de la shell propia ya trae sus colores.
                opts: base_opts(self.cols, self.rows),
                tunnels: Vec::new(),
                log_recipe: None,
            }),
            TargetRequest::Profile {
                id,
                username,
                password,
            } => {
                let resolved = profiles.resolve(&id)?;
                let chain = profiles.resolve_jumps(&id)?;
                profile_plan(
                    resolved,
                    chain,
                    vault.as_ref(),
                    username,
                    password,
                    (&global_log, state.paths.logs()),
                    opts,
                )
            }
        }
    }
}

/// Un perfil usado como bastión desde la conexión rápida: él y sus propios saltos.
fn bastion_chain(profiles: &ProfileStore, id: &str) -> Result<Vec<Resolved>, CmdError> {
    let bastion = profiles.resolve(id)?;
    if bastion.protocol != Protocol::Ssh {
        return Err(termx_profiles::ProfileError::JumpNotSsh(bastion.name).into());
    }
    let mut chain = profiles.resolve_jumps(id)?;
    chain.push(bastion);
    Ok(chain)
}

pub fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|home| PathBuf::from(home).join(rest))
            .unwrap_or_else(|| PathBuf::from(path)),
        None => PathBuf::from(path),
    }
}

#[tauri::command]
pub async fn open_session(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ConnectRequest,
    on_data: Channel<InvokeResponseBody>,
    on_event: Channel<SessionEvent>,
) -> Result<OpenedSession, CmdError> {
    let Plan {
        mut target,
        opts,
        tunnels,
        log_recipe,
    } = request.plan(&state)?;
    match &target {
        termx_session::Target::Telnet { .. } => {
            crate::edition::require(crate::edition::Capability::Telnet)?
        }
        termx_session::Target::Serial(_) => {
            crate::edition::require(crate::edition::Capability::Serial)?
        }
        _ => {}
    }
    // known_hosts propio + diálogo en la UI (TOFU), en el destino y en cada bastión.
    // Nunca se acepta una llave a ciegas.
    let policy = HostKeyPolicy::Verify(Arc::new(TofuVerifier::new(
        state.known_hosts.clone(),
        UiPrompt {
            app: app.clone(),
            prompts: state.host_key_prompts.clone(),
        },
    )));
    // Cada salto puede pedir su propio código o el toque de la llave física.
    let hooks = AuthHooks {
        interaction: Some(Arc::new(UiAuth {
            app,
            prompts: state.auth_prompts.clone(),
        })),
        security_key: Some(Arc::new(termx_fido::SystemSecurityKey)),
    };
    let verify_all = |cfg: &mut SshConfig| {
        cfg.host_key = policy.clone();
        cfg.hooks = hooks.clone();
        for hop in &mut cfg.jump {
            hop.host_key = policy.clone();
            hop.hooks = hooks.clone();
        }
    };
    match &mut target {
        termx_session::Target::Ssh(cfg) => verify_all(cfg),
        termx_session::Target::Telnet { via: Some(cfg), .. } => verify_all(cfg),
        _ => {}
    }
    let sink = ChannelSink {
        data: on_data,
        events: on_event,
    };
    let profile_hint = opts.manual_hint;
    let session = termx_session::open_target(target, opts, sink).await?;
    let info = session.info.clone();
    let mut live = LiveSession::new(session, profile_hint);
    live.log_recipe = log_recipe;
    let live = Arc::new(live);
    let (tunnels, tunnel_errors) = open_profile_tunnels(&live, tunnels).await;
    let id = state.insert(live);
    Ok(OpenedSession {
        id,
        protocol: info.protocol,
        banner: info.banner,
        jumps: info.jumps,
        host_fingerprint: info.host_fingerprint,
        log_path: info.log_path,
        log_error: info.log_error,
        tunnels,
        tunnel_errors,
    })
}

/// Shells que la terminal local puede abrir en este equipo (la predeterminada primero).
#[tauri::command]
pub fn local_shells() -> Vec<termx_local::ShellInfo> {
    termx_local::available_shells()
}

/// xterm.js confirma bytes ya pintados (control de flujo).
#[tauri::command]
pub fn ack_session(state: State<'_, AppState>, id: SessionId, bytes: usize) {
    if let Some(s) = state.get(id) {
        s.ack(bytes);
    }
}

pub(crate) fn session(state: &AppState, id: SessionId) -> Result<Arc<LiveSession>, CmdError> {
    state
        .get(id)
        .ok_or_else(|| CmdError::new("notFound", "sesión no encontrada"))
}

#[tauri::command]
pub async fn write_session(
    state: State<'_, AppState>,
    id: SessionId,
    data: String,
) -> Result<(), CmdError> {
    Ok(session(&state, id)?.write(data.into_bytes()).await?)
}

#[tauri::command]
pub async fn resize_session(
    state: State<'_, AppState>,
    id: SessionId,
    cols: u32,
    rows: u32,
) -> Result<(), CmdError> {
    Ok(session(&state, id)?
        .resize(cols.max(1), rows.max(1))
        .await?)
}

/// Fabricante forzado desde la pestaña (capa 4 con `force`). `None` = volver a la
/// detección automática (con la pista del perfil, si la tenía).
#[tauri::command]
pub async fn session_set_vendor(
    state: State<'_, AppState>,
    id: SessionId,
    vendor: Option<termx_fingerprint::Vendor>,
) -> Result<(), CmdError> {
    let s = session(&state, id)?;
    let hint = match vendor.filter(|v| *v != termx_fingerprint::Vendor::Unknown) {
        Some(vendor) => Some(termx_fingerprint::ManualHint {
            vendor,
            os: termx_fingerprint::NetOs::Unknown,
            force: true,
        }),
        None => s.profile_hint,
    };
    s.set_manual_hint(hint).await;
    Ok(())
}

/// Botón Log: empieza o para de grabar la sesión abierta. Devuelve la ruta del log activo
/// (`None` = parado). La terminal local no graba.
#[tauri::command]
pub async fn session_log(
    state: State<'_, AppState>,
    id: SessionId,
    on: bool,
) -> Result<Option<String>, CmdError> {
    let s = session(&state, id)?;
    let opts = if on {
        let recipe = s
            .log_recipe
            .as_ref()
            .ok_or_else(|| CmdError::new("logUnavailable", "esta sesión no graba log"))?;
        Some(recipe.options()?)
    } else {
        None
    };
    s.set_log(opts.as_ref())
        .map(|p| p.map(|p| p.display().to_string()))
        .map_err(|e| CmdError::new("logFailed", e.to_string()))
}

#[tauri::command]
pub async fn close_session(state: State<'_, AppState>, id: SessionId) -> Result<(), CmdError> {
    if let Some(session) = state.remove(id) {
        let tunnels: Vec<_> = session
            .tunnels
            .lock()
            .map(|mut t| t.drain(..).collect())
            .unwrap_or_default();
        for t in tunnels {
            t.forward.stop().await;
        }
        if let Some(sftp) = session.sftp.lock().await.take() {
            sftp.close().await;
        }
        session.close().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use termx_profiles::{NodeKind, Settings, TunnelKind};
    use termx_vault::{CredentialInput, KdfParams};

    fn ssh_of(plan: Plan) -> (SshConfig, SessionOptions) {
        match plan.target {
            termx_session::Target::Ssh(cfg) => (cfg, plan.opts),
            other => panic!("se esperaba SSH: {other:?}"),
        }
    }

    #[test]
    fn parses_quick_connect() {
        let req: ConnectRequest = serde_json::from_str(
            r#"{"target":{"kind":"quick","host":" 10.0.0.1 ","port":22,"user":"admin",
                "auth":{"kind":"key","path":"~/.ssh/id_ed25519","passphrase":""}},
                "cols":120,"rows":32}"#,
        )
        .unwrap();
        let state = AppState::new(&std::env::temp_dir().join("termx-desktop-test-quick"));
        let (cfg, opts) = ssh_of(req.plan(&state).unwrap());
        assert_eq!(cfg.host, "10.0.0.1");
        assert!(!cfg.legacy_algorithms);
        assert!(cfg.jump.is_empty());
        assert!(opts.flow_control, "la app siempre usa control de flujo");
        assert!(opts.log.is_none());
        assert_eq!((opts.cols, opts.rows), (120, 32));
        match cfg.auth {
            SshAuth::PrivateKey {
                path, passphrase, ..
            } => {
                assert!(path.ends_with(".ssh/id_ed25519"));
                assert!(passphrase.is_none(), "passphrase vacía = sin passphrase");
            }
            other => panic!("auth inesperada: {other:?}"),
        }
    }

    #[test]
    fn parses_quick_telnet_and_serial() {
        let state = AppState::new(&std::env::temp_dir().join("termx-desktop-test-quick2"));
        let req: ConnectRequest = serde_json::from_str(
            r#"{"target":{"kind":"quick","protocol":"telnet","host":"10.0.0.9","port":0,
                "user":"ops","auth":{"kind":"password","password":"x"}},"cols":80,"rows":24}"#,
        )
        .unwrap();
        match req.plan(&state).unwrap().target {
            termx_session::Target::Telnet { cfg, via, .. } => {
                assert_eq!(cfg.port, 23, "puerto por defecto de Telnet");
                let login = cfg.login.unwrap();
                assert_eq!(login.username.as_deref(), Some("ops"));
                assert_eq!(login.password.as_deref(), Some("x"));
                assert!(via.is_none());
            }
            other => panic!("{other:?}"),
        }
        let req: ConnectRequest = serde_json::from_str(
            r#"{"target":{"kind":"quick","protocol":"serial","log":true,
                "serial":{"port":"/dev/ttyUSB0","baudRate":115200,"dataBits":8,"parity":"even",
                "stopBits":1,"flowControl":"hardware"}},"cols":80,"rows":24}"#,
        )
        .unwrap();
        let plan = req.plan(&state).unwrap();
        assert!(
            plan.opts
                .log
                .unwrap()
                .path
                .to_string_lossy()
                .contains("_dev_ttyUSB0")
        );
        match plan.target {
            termx_session::Target::Serial(s) => {
                assert_eq!(s.describe(), "/dev/ttyUSB0 · 115200 8E1 RTS/CTS")
            }
            other => panic!("{other:?}"),
        }
        let req: ConnectRequest = serde_json::from_str(
            r#"{"target":{"kind":"quick","protocol":"serial"},"cols":80,"rows":24}"#,
        )
        .unwrap();
        assert_eq!(req.plan(&state).err().unwrap().code, "missingSerialPort");
    }

    #[test]
    fn command_line_targets_ask_for_what_is_missing_and_local_shell_plans() {
        let state = AppState::new(&std::env::temp_dir().join("termx-desktop-test-cmdline"));
        // `ssh 10.0.0.1` desde la línea de comando: sin usuario ni contraseña, la UI pregunta.
        let plan = |json: &str| {
            serde_json::from_str::<ConnectRequest>(json)
                .unwrap()
                .plan(&state)
        };
        let no_user =
            plan(r#"{"target":{"kind":"quick","host":"10.0.0.1","port":22},"cols":80,"rows":24}"#);
        assert_eq!(no_user.err().unwrap().code, "needsUsername");
        let no_pass = plan(
            r#"{"target":{"kind":"quick","host":"10.0.0.1","port":22,"user":"admin"},"cols":80,"rows":24}"#,
        );
        assert_eq!(no_pass.err().unwrap().code, "needsPassword");
        // Terminal local: un id desconocido cae en la shell predeterminada.
        let local =
            plan(r#"{"target":{"kind":"local","shell":"no-existe"},"cols":80,"rows":24}"#).unwrap();
        match local.target {
            termx_session::Target::Local(cfg) => {
                assert_eq!(cfg.program, termx_local::LocalConfig::from_id(None).program)
            }
            other => panic!("{other:?}"),
        }
        assert!(local.opts.highlight.is_none());
    }

    fn vault_with_password() -> (Vault, String) {
        let path = std::env::temp_dir()
            .join(format!("termx-desktop-test-{}", std::process::id()))
            .join(format!("{}.json", rand_name()));
        let mut v = Vault::create(path, "maestra", KdfParams::fast_insecure()).unwrap();
        let id = v
            .insert(CredentialInput {
                label: "acme".into(),
                username: Some("netops".into()),
                note: None,
                secret: Secret::password("s3creto"),
            })
            .unwrap();
        (v, id)
    }

    fn rand_name() -> String {
        format!("{:?}", std::time::Instant::now()).replace(|c: char| !c.is_alphanumeric(), "")
    }

    fn plan_for(
        store: &ProfileStore,
        id: &str,
        vault: Option<&Vault>,
        user: Option<&str>,
        pass: Option<&str>,
    ) -> Result<Plan, CmdError> {
        profile_plan(
            store.resolve(id)?,
            store.resolve_jumps(id)?,
            vault,
            user.map(Into::into),
            pass.map(Into::into),
            (&LogConfig::default(), "/logs".into()),
            base_opts(80, 24),
        )
    }

    #[test]
    fn profile_uses_vault_credential_and_inherited_settings() {
        let (vault, cred) = vault_with_password();
        let mut store = ProfileStore::default();
        let folder = store
            .add(
                None,
                NodeKind::Folder,
                "ACME",
                Settings {
                    auth: Some(AuthSetting::Vault {
                        credential_id: cred,
                    }),
                    legacy_algorithms: Some(true),
                    logging: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        let id = store
            .add(
                Some(&folder),
                NodeKind::Session,
                "rt 01",
                Settings {
                    host: Some("10.0.0.1".into()),
                    ..Default::default()
                },
            )
            .unwrap();

        let err = plan_for(&store, &id, None, None, None).err().unwrap();
        assert_eq!(err.code, "vaultLocked");

        let (cfg, opts) = ssh_of(plan_for(&store, &id, Some(&vault), None, None).unwrap());
        assert_eq!(cfg.user, "netops", "usuario de la credencial");
        assert!(cfg.legacy_algorithms);
        assert!(matches!(cfg.auth, SshAuth::Password(ref p) if p == "s3creto"));
        let log = opts.log.unwrap();
        assert!(log.path.starts_with("/logs"));
        assert!(log.timestamps);
    }

    #[test]
    fn prompt_profile_needs_password_and_username() {
        let mut store = ProfileStore::default();
        let id = store
            .add(
                None,
                NodeKind::Session,
                "lab",
                Settings {
                    host: Some("lab".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let err = |u: Option<&str>, p: Option<&str>| {
            plan_for(&store, &id, None, u, p).err().map(|e| e.code)
        };
        assert_eq!(err(None, None), Some("needsPassword"));
        assert_eq!(err(None, Some("x")), Some("needsUsername"));
        assert_eq!(err(Some("ops"), Some("x")), None);
    }

    #[test]
    fn profile_with_bastion_chain_tunnels_and_telnet_via_bastion() {
        let (vault, cred) = vault_with_password();
        let mut store = ProfileStore::default();
        let with_vault = |host: &str| Settings {
            host: Some(host.into()),
            auth: Some(AuthSetting::Vault {
                credential_id: cred.clone(),
            }),
            ..Default::default()
        };
        let edge = store
            .add(None, NodeKind::Session, "edge", with_vault("203.0.113.1"))
            .unwrap();
        let dc = store
            .add(
                None,
                NodeKind::Session,
                "dc",
                Settings {
                    jump: Some(edge.clone()),
                    ..with_vault("10.0.0.2")
                },
            )
            .unwrap();
        let tunnel = TunnelSpec {
            kind: TunnelKind::Local,
            bind_addr: String::new(),
            bind_port: 8443,
            dest_host: "10.1.1.1".into(),
            dest_port: 443,
        };
        let rt = store
            .add(
                None,
                NodeKind::Session,
                "rt",
                Settings {
                    jump: Some(dc.clone()),
                    tunnels: Some(vec![tunnel.clone()]),
                    ..with_vault("10.1.1.1")
                },
            )
            .unwrap();
        let plan = plan_for(&store, &rt, Some(&vault), None, None).unwrap();
        assert_eq!(plan.tunnels, [tunnel]);
        let (cfg, _) = ssh_of(plan);
        let hops: Vec<_> = cfg.jump.iter().map(|j| j.host.as_str()).collect();
        assert_eq!(hops, ["203.0.113.1", "10.0.0.2"]);
        assert_eq!(cfg.jump[0].user, "netops", "cada salto con su credencial");

        // Telnet detrás del mismo bastión: viaja por SSH hasta "dc".
        let old = store
            .add(
                None,
                NodeKind::Session,
                "switch viejo",
                Settings {
                    protocol: Some(Protocol::Telnet),
                    jump: Some(dc.clone()),
                    ..with_vault("10.9.9.9")
                },
            )
            .unwrap();
        match plan_for(&store, &old, Some(&vault), None, None)
            .unwrap()
            .target
        {
            termx_session::Target::Telnet { cfg, via, .. } => {
                assert_eq!(cfg.port, 23);
                assert_eq!(cfg.login.unwrap().password.as_deref(), Some("s3creto"));
                let via = via.unwrap();
                assert_eq!(via.host, "10.0.0.2");
                assert_eq!(via.jump[0].host, "203.0.113.1");
            }
            other => panic!("{other:?}"),
        }

        // Un bastión que pide la contraseña al conectar no sirve en una cadena.
        let prompt = store
            .add(
                None,
                NodeKind::Session,
                "pregunta",
                Settings {
                    host: Some("10.0.0.3".into()),
                    username: Some("ops".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let behind = store
            .add(
                None,
                NodeKind::Session,
                "detrás",
                Settings {
                    jump: Some(prompt),
                    ..with_vault("10.2.2.2")
                },
            )
            .unwrap();
        let err = plan_for(&store, &behind, Some(&vault), None, None)
            .err()
            .unwrap();
        assert_eq!(err.code, "jumpNeedsCredential");
        assert_eq!(err.hop.as_deref(), Some("pregunta"));
    }

    #[test]
    fn agent_and_proxy_come_from_the_profile() {
        let (vault, cred) = vault_with_password();
        let mut store = ProfileStore::default();
        let id = store
            .add(
                None,
                NodeKind::Session,
                "core",
                Settings {
                    host: Some("10.0.0.1".into()),
                    username: Some("ops".into()),
                    auth: Some(AuthSetting::Agent {
                        socket: Some("  ".into()),
                        fingerprint: Some("SHA256:abc".into()),
                    }),
                    proxy: Some(ProxySetting {
                        kind: ProxyKind::Http,
                        host: " proxy.corp ".into(),
                        port: 3128,
                        credential_id: Some(cred),
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        // La contraseña del proxy vive en la bóveda.
        let err = plan_for(&store, &id, None, None, None).err().unwrap();
        assert_eq!(err.code, "vaultLocked");

        let (cfg, _) = ssh_of(plan_for(&store, &id, Some(&vault), None, None).unwrap());
        assert!(matches!(
            cfg.auth,
            SshAuth::Agent { socket: None, fingerprint: Some(ref f) } if f == "SHA256:abc"
        ));
        let proxy = cfg.proxy.unwrap();
        assert_eq!((proxy.host.as_str(), proxy.port), ("proxy.corp", 3128));
        let auth = proxy.auth.unwrap();
        assert_eq!(
            (auth.username.as_str(), auth.password.as_str()),
            ("netops", "s3creto")
        );
    }

    #[test]
    fn expand_home_leaves_absolute_paths() {
        assert_eq!(expand_home("/etc/key"), PathBuf::from("/etc/key"));
    }
}
