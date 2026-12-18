//! Comandos IPC de sesión. Capa fina: traduce peticiones de la UI a `termx-session`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, State};
use termx_profiles::{AuthSetting, Resolved};
use termx_session::{LogOptions, SessionEvent, SessionOptions, SessionSink};
use termx_ssh::known_hosts::TofuVerifier;
use termx_ssh::{HostKeyPolicy, SshAuth, SshConfig};
use termx_vault::Secret;

use super::error::CmdError;
use super::host_key::UiPrompt;
use crate::state::{AppState, SessionId};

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
}

/// Qué abrir: conexión rápida (formulario) o un perfil guardado del árbol.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    #[serde(rename_all = "camelCase")]
    Quick {
        host: String,
        port: u16,
        user: String,
        auth: AuthRequest,
        #[serde(default)]
        legacy: bool,
        #[serde(default)]
        log: bool,
    },
    /// `username` y `password` solo si la UI tuvo que preguntarlos (`needsUsername`,
    /// `needsPassword`).
    #[serde(rename_all = "camelCase")]
    Profile {
        id: String,
        username: Option<String>,
        password: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub target: Target,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedSession {
    pub id: SessionId,
    pub banner: String,
    pub host_fingerprint: Option<String>,
    pub log_path: Option<String>,
    pub log_error: Option<String>,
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
    cfg: SshConfig,
    opts: SessionOptions,
}

fn base_opts(cols: u32, rows: u32) -> SessionOptions {
    SessionOptions {
        cols: cols.max(1),
        rows: rows.max(1),
        flow_control: true,
        ..Default::default()
    }
}

fn quick_plan(
    host: String,
    port: u16,
    user: String,
    auth: AuthRequest,
    legacy: bool,
    log_dir: Option<PathBuf>,
    opts: SessionOptions,
) -> Plan {
    let auth = match auth {
        AuthRequest::Password { password } => SshAuth::Password(password),
        AuthRequest::Key { path, passphrase } => SshAuth::PrivateKey {
            path: expand_home(&path),
            passphrase: passphrase.filter(|p| !p.is_empty()),
        },
    };
    let log = log_dir.map(|dir| LogOptions::in_dir(&dir, &format!("{user}@{host}"), true));
    let mut cfg = SshConfig::new(host, port, user, auth);
    cfg.legacy_algorithms = legacy;
    Plan {
        cfg,
        opts: SessionOptions { log, ..opts },
    }
}

/// Perfil resuelto + bóveda → configuración SSH. Los secretos solo pasan por aquí.
fn profile_plan(
    r: Resolved,
    vault: Option<&termx_vault::Vault>,
    username: Option<String>,
    password: Option<String>,
    default_log_dir: PathBuf,
    opts: SessionOptions,
) -> Result<Plan, CmdError> {
    let credential = |id: &str| -> Result<&termx_vault::Credential, CmdError> {
        let vault = vault.ok_or_else(CmdError::vault_locked)?;
        vault.get(id).ok_or_else(|| {
            CmdError::new(
                "credentialMissing",
                "la credencial del perfil ya no existe en la bóveda",
            )
        })
    };
    let mut vault_user = None;
    let auth = match &r.auth {
        AuthSetting::Prompt => match password {
            Some(p) => SshAuth::Password(p),
            None => return Err(CmdError::new("needsPassword", "contraseña requerida")),
        },
        AuthSetting::Vault { credential_id } => {
            let c = credential(credential_id)?;
            vault_user = c.username.clone();
            match &c.secret {
                Secret::Password { password } => SshAuth::Password(password.to_string()),
                Secret::PrivateKey { pem, passphrase } => SshAuth::PrivateKeyPem {
                    pem: pem.to_string(),
                    passphrase: passphrase.as_ref().map(|p| p.to_string()),
                },
            }
        }
        AuthSetting::KeyFile {
            path,
            passphrase_credential_id,
        } => {
            let passphrase = match passphrase_credential_id {
                Some(id) => match &credential(id)?.secret {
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
            }
        }
    };
    let user = r
        .username
        .clone()
        .or(vault_user)
        .or(username)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| CmdError::new("needsUsername", "usuario requerido"))?;
    let log = r.logging.then(|| {
        let dir = r
            .log_dir
            .as_deref()
            .map(expand_home)
            .unwrap_or(default_log_dir);
        LogOptions::in_dir(&dir, &r.name, true)
    });
    let mut cfg = SshConfig::new(r.host, r.port, user, auth);
    cfg.legacy_algorithms = r.legacy_algorithms;
    cfg.term = r.term;
    cfg.keepalive = (r.keepalive_secs > 0).then(|| Duration::from_secs(r.keepalive_secs.into()));
    Ok(Plan {
        cfg,
        opts: SessionOptions {
            manual_hint: r.device,
            log,
            ..opts
        },
    })
}

impl ConnectRequest {
    fn plan(self, state: &AppState) -> Result<Plan, CmdError> {
        let opts = base_opts(self.cols, self.rows);
        match self.target {
            Target::Quick {
                host,
                port,
                user,
                auth,
                legacy,
                log,
            } => Ok(quick_plan(
                host.trim().to_string(),
                port,
                user.trim().to_string(),
                auth,
                legacy,
                log.then(|| state.paths.logs()),
                opts,
            )),
            Target::Profile {
                id,
                username,
                password,
            } => {
                let resolved = state
                    .profiles
                    .lock()
                    .map_err(|_| CmdError::internal("lock de perfiles"))?
                    .resolve(&id)?;
                let vault = state
                    .vault
                    .lock()
                    .map_err(|_| CmdError::internal("lock de bóveda"))?;
                profile_plan(
                    resolved,
                    vault.as_ref(),
                    username,
                    password,
                    state.paths.logs(),
                    opts,
                )
            }
        }
    }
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
    let Plan { mut cfg, opts } = request.plan(&state)?;
    // known_hosts propio + diálogo en la UI (TOFU). Nunca se acepta una llave a ciegas.
    cfg.host_key = HostKeyPolicy::Verify(Arc::new(TofuVerifier::new(
        state.known_hosts.clone(),
        UiPrompt {
            app,
            prompts: state.host_key_prompts.clone(),
        },
    )));
    let sink = ChannelSink {
        data: on_data,
        events: on_event,
    };
    let session = termx_session::open(&cfg, opts, sink).await?;
    let info = session.info.clone();
    let id = state.insert(session);
    Ok(OpenedSession {
        id,
        banner: info.banner,
        host_fingerprint: info.host_fingerprint,
        log_path: info.log_path,
        log_error: info.log_error,
    })
}

/// xterm.js confirma bytes ya pintados (control de flujo).
#[tauri::command]
pub fn ack_session(state: State<'_, AppState>, id: SessionId, bytes: usize) {
    if let Some(s) = state.get(id) {
        s.ack(bytes);
    }
}

#[tauri::command]
pub async fn write_session(
    state: State<'_, AppState>,
    id: SessionId,
    data: String,
) -> Result<(), CmdError> {
    let session = state
        .get(id)
        .ok_or_else(|| CmdError::new("notFound", "sesión no encontrada"))?;
    Ok(session.write(data.into_bytes()).await?)
}

#[tauri::command]
pub async fn resize_session(
    state: State<'_, AppState>,
    id: SessionId,
    cols: u32,
    rows: u32,
) -> Result<(), CmdError> {
    let session = state
        .get(id)
        .ok_or_else(|| CmdError::new("notFound", "sesión no encontrada"))?;
    Ok(session.resize(cols.max(1), rows.max(1)).await?)
}

#[tauri::command]
pub async fn close_session(state: State<'_, AppState>, id: SessionId) -> Result<(), CmdError> {
    if let Some(session) = state.remove(id) {
        session.close().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use termx_profiles::{NodeKind, ProfileStore, Settings};
    use termx_vault::{CredentialInput, KdfParams, Vault};

    #[test]
    fn parses_quick_connect() {
        let req: ConnectRequest = serde_json::from_str(
            r#"{"target":{"kind":"quick","host":" 10.0.0.1 ","port":22,"user":"admin",
                "auth":{"kind":"key","path":"~/.ssh/id_ed25519","passphrase":""}},
                "cols":120,"rows":32}"#,
        )
        .unwrap();
        let state = AppState::new(&std::env::temp_dir().join("termx-desktop-test-quick"));
        let Plan { cfg, opts } = req.plan(&state).unwrap();
        assert_eq!(cfg.host, "10.0.0.1");
        assert!(!cfg.legacy_algorithms);
        assert!(opts.flow_control, "la app siempre usa control de flujo");
        assert!(opts.log.is_none());
        assert_eq!((opts.cols, opts.rows), (120, 32));
        match cfg.auth {
            SshAuth::PrivateKey { path, passphrase } => {
                assert!(path.ends_with(".ssh/id_ed25519"));
                assert!(passphrase.is_none(), "passphrase vacía = sin passphrase");
            }
            other => panic!("auth inesperada: {other:?}"),
        }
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
        let r = store.resolve(&id).unwrap();

        let err = profile_plan(
            r.clone(),
            None,
            None,
            None,
            "/logs".into(),
            base_opts(80, 24),
        )
        .err()
        .unwrap();
        assert_eq!(err.code, "vaultLocked");

        let Plan { cfg, opts } = profile_plan(
            r,
            Some(&vault),
            None,
            None,
            "/logs".into(),
            base_opts(80, 24),
        )
        .unwrap();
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
        let r = store.resolve(&id).unwrap();
        let err = |u: Option<&str>, p: Option<&str>| {
            profile_plan(
                r.clone(),
                None,
                u.map(Into::into),
                p.map(Into::into),
                "/l".into(),
                base_opts(80, 24),
            )
            .err()
            .map(|e| e.code)
        };
        assert_eq!(err(None, None), Some("needsPassword"));
        assert_eq!(err(None, Some("x")), Some("needsUsername"));
        assert_eq!(err(Some("ops"), Some("x")), None);
    }

    #[test]
    fn expand_home_leaves_absolute_paths() {
        assert_eq!(expand_home("/etc/key"), PathBuf::from("/etc/key"));
    }
}
