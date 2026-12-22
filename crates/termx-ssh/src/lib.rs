//! # termx-ssh
//!
//! Capa de transporte SSH de TermX. Responsabilidades:
//!
//! * Conectar con `russh`, directo o por un proxy HTTP/SOCKS5: ver [`proxy`].
//! * Autenticar con contraseña, llave, certificado, agente o llave física, y con el código
//!   de doble factor si el servidor lo pide: ver [`auth`].
//! * Capturar el banner `SSH-2.0-...` del servidor (Capa 1 del fingerprinting).
//! * Abrir un canal con PTY + shell y exponerlo como dos extremos desacoplados:
//!   - `PtySession::events`: flujo de salida (`mpsc`, acotado → backpressure natural).
//!   - `PtyWriter`: handle clonable para teclado, pegado, Multi-Exec y redimensionado.
//!
//! * Verificar la llave del host: fija (`Pinned`) o con un verificador asíncrono
//!   (`Verify`), que en la app es `known_hosts` propio + pregunta al usuario (TOFU).
//! * Saltar por uno o varios bastiones (ProxyJump encadenado): cada salto abre un canal
//!   `direct-tcpip` en el anterior y la siguiente conexión SSH viaja dentro de él.
//! * Túneles locales (`-L`), remotos (`-R`) y dinámicos (`-D`, SOCKS5): ver [`forward`].
//!
//! Nada aquí bloquea: cada sesión vive en tareas Tokio propias y la UI solo
//! recibe mensajes.

pub mod auth;
pub mod forward;
pub mod known_hosts;
pub mod proxy;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use russh::client::{self, Handle, Msg};
use russh::keys::{HashAlg, PublicKey, decode_secret_key};
use russh::{ChannelMsg, ChannelWriteHalf, Disconnect, Preferred, cipher, kex};
use tokio::sync::mpsc;

pub use auth::{
    AgentKey, AuthField, AuthHooks, AuthInteraction, AuthQuestion, CertificateInfo, QuestionKind,
    SecurityKey, SecurityKeyError, SecurityKeyRequest, SecurityKeySignature, agent_keys,
    inspect_certificate,
};
pub use proxy::{ProxyAuth, ProxyConfig, ProxyError, ProxyKind};
pub use termx_core::TermEvent as PtyEvent;

/// Errores de la capa SSH.
#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("error SSH: {0}")]
    Russh(#[from] russh::Error),
    #[error("llave privada inválida: {0}")]
    Key(#[from] russh::keys::Error),
    #[error("autenticación rechazada por el servidor")]
    AuthRejected,
    #[error("autenticación cancelada")]
    AuthCancelled,
    #[error("el servidor pide además otro método: {0}")]
    MoreAuthRequired(String),
    #[error("no se pudo usar el agente SSH: {0}")]
    AgentUnavailable(String),
    #[error("el agente SSH no tiene la llave")]
    AgentEmpty,
    #[error("el servidor cortó tras probar {0} llaves del agente")]
    AgentTooManyKeys(usize),
    #[error("certificado inválido: {0}")]
    BadCertificate(String),
    #[error("el certificado caducó")]
    CertificateExpired,
    #[error(transparent)]
    SecurityKey(SecurityKeyError),
    #[error(transparent)]
    Proxy(#[from] ProxyError),
    #[error("la llave del host no coincide con la esperada ({0})")]
    HostKeyMismatch(String),
    #[error("llave del host rechazada ({0})")]
    HostKeyRejected(String),
    #[error("el canal PTY se cerró")]
    ChannelClosed,
    /// Falló un salto intermedio (bastión) o la conexión a través de él.
    #[error("salto {hop}: {source}")]
    Jump { hop: String, source: Box<SshError> },
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("túnel: {0}")]
    Forward(String),
    #[error("{0}")]
    Unsupported(String),
}

impl SshError {
    /// El error de fondo, sin los envoltorios de salto (para clasificarlo).
    pub fn root(&self) -> &SshError {
        match self {
            Self::Jump { source, .. } => source.root(),
            other => other,
        }
    }
}

pub type Result<T> = std::result::Result<T, SshError>;

impl From<russh::SendError> for SshError {
    fn from(_: russh::SendError) -> Self {
        russh::Error::SendError.into()
    }
}

/// Método de autenticación. En la app real las credenciales salen de la bóveda cifrada
/// (`termx-vault`) y nunca se guardan en texto plano en el perfil de sesión.
#[derive(Clone)]
pub enum SshAuth {
    Password(String),
    PrivateKey {
        path: PathBuf,
        passphrase: Option<String>,
        /// Certificado OpenSSH. `None` = se usa `<path>-cert.pub` si existe.
        certificate: Option<PathBuf>,
    },
    /// Llave en memoria (formato OpenSSH o PEM), p. ej. descifrada de la bóveda.
    PrivateKeyPem {
        pem: String,
        passphrase: Option<String>,
        /// Contenido del certificado OpenSSH.
        certificate: Option<String>,
    },
    /// Llaves del agente SSH del sistema (ssh-agent, Pageant, 1Password…).
    Agent {
        /// Otro agente que no sea el predeterminado: ruta del socket o de la tubería.
        socket: Option<String>,
        /// `SHA256:…` de la única llave a usar. `None` = probarlas todas.
        fingerprint: Option<String>,
    },
}

impl std::fmt::Debug for SshAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SshAuth::Password(_) => f.write_str("Password(***)"),
            SshAuth::PrivateKey { path, .. } => write!(f, "PrivateKey({})", path.display()),
            SshAuth::PrivateKeyPem { .. } => f.write_str("PrivateKeyPem(***)"),
            SshAuth::Agent { fingerprint, .. } => {
                write!(f, "Agent({})", fingerprint.as_deref().unwrap_or("*"))
            }
        }
    }
}

/// Decide si se confía en la llave que presenta el servidor. La app lo implementa
/// con `known_hosts` + un diálogo; los tests, con respuestas fijas.
#[async_trait::async_trait]
pub trait HostKeyVerifier: Send + Sync + 'static {
    /// `true` = continuar la conexión. Se llama una vez por conexión, antes de autenticar.
    async fn verify(&self, host: &str, port: u16, key: &PublicKey) -> bool;
}

/// Política de verificación de la llave del host.
#[derive(Clone, Default)]
pub enum HostKeyPolicy {
    /// Solo para la PoC / laboratorio. La app real usa `Verify` (known_hosts, TOFU).
    #[default]
    AcceptAny,
    /// Huella SHA-256 esperada, formato OpenSSH (`SHA256:...`).
    Pinned(String),
    /// Verificador asíncrono (known_hosts propio + pregunta al usuario).
    Verify(Arc<dyn HostKeyVerifier>),
}

impl std::fmt::Debug for HostKeyPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AcceptAny => f.write_str("AcceptAny"),
            Self::Pinned(fp) => write!(f, "Pinned({fp})"),
            Self::Verify(_) => f.write_str("Verify(..)"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    pub host_key: HostKeyPolicy,
    /// Habilita KEX/cifrados antiguos (DH-group14-sha1, AES-CBC…) que siguen
    /// presentes en equipos de red legacy. Desactivado por defecto.
    pub legacy_algorithms: bool,
    pub keepalive: Option<Duration>,
    pub term: String,
    /// Bastiones por los que pasar, en orden (el primero se conecta por TCP). Cada uno
    /// usa su propia autenticación y su propia política de llave de host. El campo
    /// `jump` de cada salto se ignora.
    pub jump: Vec<SshConfig>,
    /// Proxy por el que sale la conexión TCP. Tras un bastión no se usa: ahí cuenta el del
    /// primer salto.
    pub proxy: Option<ProxyConfig>,
    /// Preguntas al usuario y llave física.
    pub hooks: AuthHooks,
}

impl SshConfig {
    /// `usuario@host:puerto`, para mensajes y logs.
    pub fn label(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }
}

impl SshConfig {
    pub fn new(host: impl Into<String>, port: u16, user: impl Into<String>, auth: SshAuth) -> Self {
        Self {
            host: host.into(),
            port,
            user: user.into(),
            auth,
            host_key: HostKeyPolicy::default(),
            legacy_algorithms: false,
            keepalive: Some(Duration::from_secs(30)),
            term: "xterm-256color".into(),
            jump: Vec::new(),
            proxy: None,
            hooks: AuthHooks::default(),
        }
    }
}

/// Handler de eventos de russh. Guarda el banner del servidor y la huella de su llave.
struct ClientHandler {
    host: String,
    port: u16,
    banner: Arc<OnceLock<String>>,
    host_key: HostKeyPolicy,
    seen_fingerprint: Arc<OnceLock<String>>,
    remote_forwards: RemoteForwards,
}

/// Túneles remotos activos: (dirección, puerto) en el servidor → destino local.
pub(crate) type RemoteForwards = Arc<Mutex<HashMap<(String, u32), forward::RemoteTarget>>>;

impl client::Handler for ClientHandler {
    type Error = SshError;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let key = match key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            russh::keys::PublicKeyOrCertificate::Certificate(cert) => {
                PublicKey::from(cert.public_key().clone())
            }
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let _ = self.seen_fingerprint.set(fingerprint.clone());
        match &self.host_key {
            HostKeyPolicy::AcceptAny => {
                tracing::warn!(%fingerprint, "llave de host aceptada sin verificar (modo PoC)");
                Ok(true)
            }
            HostKeyPolicy::Pinned(expected) if *expected == fingerprint => Ok(true),
            HostKeyPolicy::Pinned(_) => Err(SshError::HostKeyMismatch(fingerprint)),
            HostKeyPolicy::Verify(verifier) => {
                if verifier.verify(&self.host, self.port, &key).await {
                    Ok(true)
                } else {
                    Err(SshError::HostKeyRejected(fingerprint))
                }
            }
        }
    }

    async fn kex_done(
        &mut self,
        _shared_secret: Option<&[u8]>,
        _names: &russh::Names,
        session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        let id = String::from_utf8_lossy(session.remote_sshid())
            .trim()
            .to_string();
        let _ = self.banner.set(id);
        Ok(())
    }

    /// Conexión entrante por un túnel remoto (`-R`): se reenvía al destino local.
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        let target = self.remote_forwards.lock().ok().and_then(|map| {
            map.get(&(connected_address.to_string(), connected_port))
                .or_else(|| {
                    // Algunos servidores informan otra forma de la dirección
                    // (`localhost` ↔ `127.0.0.1`): basta con el puerto.
                    map.iter()
                        .find(|((_, p), _)| *p == connected_port)
                        .map(|(_, t)| t)
                })
                .cloned()
        });
        match target {
            Some(target) => {
                reply.accept().await;
                tokio::spawn(forward::serve_remote(channel, target));
            }
            None => {
                tracing::warn!(
                    connected_address,
                    connected_port,
                    "túnel remoto desconocido"
                );
                reply
                    .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                    .await;
            }
        }
        Ok(())
    }
}

/// Conexión SSH autenticada. Puede multiplexar varios canales (PTY, SFTP, túneles).
/// Si se llegó por bastiones, mantiene vivas sus conexiones mientras viva esta.
pub struct SshConnection {
    // El orden importa al soltar: primero el destino, luego los saltos.
    handle: Handle<ClientHandler>,
    jumps: Vec<Handle<ClientHandler>>,
    banner: String,
    host_fingerprint: Option<String>,
    remote_forwards: RemoteForwards,
}

fn client_config(cfg: &SshConfig) -> Arc<client::Config> {
    let mut preferred = Preferred::default();
    if cfg.legacy_algorithms {
        let mut kex_list = preferred.kex.to_vec();
        kex_list.extend([kex::DH_G14_SHA1, kex::DH_GEX_SHA1, kex::DH_G1_SHA1]);
        let mut ciphers = preferred.cipher.to_vec();
        ciphers.extend([
            cipher::AES_256_CBC,
            cipher::AES_192_CBC,
            cipher::AES_128_CBC,
        ]);
        preferred.kex = kex_list.into();
        preferred.cipher = ciphers.into();
    }
    Arc::new(client::Config {
        keepalive_interval: cfg.keepalive,
        nodelay: true, // latencia mínima en sesiones interactivas
        preferred,
        ..Default::default()
    })
}

/// Una conexión autenticada (un salto o el destino).
struct Hop {
    handle: Handle<ClientHandler>,
    banner: String,
    fingerprint: Option<String>,
}

/// Conecta y autentica un salto. `via` = conexión anterior de la cadena (bastión).
async fn connect_hop(
    cfg: &SshConfig,
    via: Option<&Handle<ClientHandler>>,
    remote_forwards: RemoteForwards,
) -> Result<Hop> {
    let config = client_config(cfg);
    let banner = Arc::new(OnceLock::new());
    let seen_fingerprint = Arc::new(OnceLock::new());
    let handler = ClientHandler {
        host: cfg.host.clone(),
        port: cfg.port,
        banner: banner.clone(),
        host_key: cfg.host_key.clone(),
        seen_fingerprint: seen_fingerprint.clone(),
        remote_forwards,
    };

    let mut handle = match via {
        None => match &cfg.proxy {
            None => client::connect(config, (cfg.host.as_str(), cfg.port), handler).await?,
            Some(p) => {
                let stream = proxy::connect(p, &cfg.host, cfg.port).await?;
                client::connect_stream(config, stream, handler).await?
            }
        },
        Some(bastion) => {
            // Canal direct-tcpip en el bastión → el SSH del siguiente salto viaja dentro.
            let channel = bastion
                .channel_open_direct_tcpip(cfg.host.clone(), cfg.port.into(), "127.0.0.1", 0)
                .await?;
            client::connect_stream(config, channel.into_stream(), handler).await?
        }
    };

    auth::authenticate(&mut handle, cfg).await?;
    Ok(Hop {
        handle,
        banner: banner.get().cloned().unwrap_or_default(),
        fingerprint: seen_fingerprint.get().cloned(),
    })
}

impl SshConnection {
    /// Conecta al destino, pasando antes por `cfg.jump` si hay bastiones.
    pub async fn connect(cfg: &SshConfig) -> Result<Self> {
        let remote_forwards = RemoteForwards::default();
        let mut jumps: Vec<Handle<ClientHandler>> = Vec::with_capacity(cfg.jump.len());
        for hop in &cfg.jump {
            let connected = connect_hop(hop, jumps.last(), RemoteForwards::default())
                .await
                .map_err(|e| SshError::Jump {
                    hop: hop.label(),
                    source: Box::new(e),
                })?;
            jumps.push(connected.handle);
        }
        let target = connect_hop(cfg, jumps.last(), remote_forwards.clone())
            .await
            .map_err(|e| match (jumps.is_empty(), e) {
                // Si el bastión no pudo abrir el canal hacia el destino, decirlo.
                (false, SshError::Russh(russh::Error::ChannelOpenFailure(f))) => SshError::Jump {
                    hop: cfg.jump.last().map(SshConfig::label).unwrap_or_default(),
                    source: Box::new(SshError::Forward(format!(
                        "el bastión no pudo abrir {}:{} ({f:?})",
                        cfg.host, cfg.port
                    ))),
                },
                (_, e) => e,
            })?;
        Ok(Self {
            handle: target.handle,
            jumps,
            banner: target.banner,
            host_fingerprint: target.fingerprint,
            remote_forwards,
        })
    }

    /// Número de bastiones atravesados.
    pub fn jump_count(&self) -> usize {
        self.jumps.len()
    }

    /// Banner de identificación del servidor, p. ej. `SSH-2.0-HUAWEI-1.5`.
    pub fn server_banner(&self) -> &str {
        &self.banner
    }

    pub fn host_fingerprint(&self) -> Option<&str> {
        self.host_fingerprint.as_deref()
    }

    /// Abre un canal de sesión con PTY y shell interactivo.
    pub async fn open_pty(&self, term: &str, cols: u32, rows: u32) -> Result<PtySession> {
        let channel = self.handle.channel_open_session().await?;
        channel
            .request_pty(true, term, cols, rows, 0, 0, &[])
            .await?;
        channel.request_shell(true).await?;

        let (mut read_half, write_half) = channel.split();
        // Cola acotada: si la UI se retrasa, dejamos de leer y russh deja de ampliar
        // la ventana SSH → el servidor frena. Memoria acotada por sesión.
        let (tx, rx) = mpsc::channel::<PtyEvent>(256);

        tokio::spawn(async move {
            let mut exit_status = None;
            // `clean` = el servidor cerró el canal (exit, logout). Si `wait()` devuelve
            // `None` sin EOF/Close, la conexión se cayó (red, keepalive agotado).
            let mut clean = false;
            while let Some(msg) = read_half.wait().await {
                let event = match msg {
                    ChannelMsg::Data { data } => PtyEvent::Data(data),
                    // stderr (ext = 1) se muestra igual en un terminal.
                    ChannelMsg::ExtendedData { data, .. } => PtyEvent::Data(data),
                    ChannelMsg::ExitStatus { exit_status: code } => {
                        exit_status = Some(code);
                        continue;
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => {
                        clean = true;
                        break;
                    }
                    _ => continue,
                };
                if tx.send(event).await.is_err() {
                    break; // la UI cerró la sesión
                }
            }
            let _ = tx.send(PtyEvent::Closed { exit_status, clean }).await;
        });

        Ok(PtySession {
            events: rx,
            writer: PtyWriter {
                inner: Arc::new(write_half),
            },
        })
    }

    /// Abre un canal con el subsistema `sftp` (para `termx-sftp`).
    pub async fn open_subsystem(&self, name: &str) -> Result<russh::ChannelStream<Msg>> {
        let mut channel = self.handle.channel_open_session().await?;
        channel.request_subsystem(true, name).await?;
        // Esperar la respuesta: sin esto, un servidor que no ofrece el subsistema
        // solo se notaría al agotar el tiempo del primer paquete.
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(channel.into_stream()),
                Some(ChannelMsg::Failure) | None => {
                    return Err(SshError::Unsupported(format!(
                        "el servidor no ofrece el subsistema {name}"
                    )));
                }
                Some(_) => continue,
            }
        }
    }

    /// Canal `direct-tcpip` hacia `host:port` desde el servidor (túneles locales y SOCKS).
    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
        originator: std::net::SocketAddr,
    ) -> Result<russh::ChannelStream<Msg>> {
        let channel = self
            .handle
            .channel_open_direct_tcpip(
                host.to_string(),
                port.into(),
                originator.ip().to_string(),
                originator.port().into(),
            )
            .await?;
        Ok(channel.into_stream())
    }

    /// `true` si la conexión con el servidor sigue abierta.
    pub fn is_open(&self) -> bool {
        !self.handle.is_closed()
    }

    pub async fn disconnect(&self) -> Result<()> {
        self.handle
            .disconnect(Disconnect::ByApplication, "bye", "es")
            .await?;
        for jump in self.jumps.iter().rev() {
            let _ = jump
                .disconnect(Disconnect::ByApplication, "bye", "es")
                .await;
        }
        Ok(())
    }
}

/// Sesión interactiva: un receptor de eventos y un escritor clonable.
pub struct PtySession {
    pub events: mpsc::Receiver<PtyEvent>,
    pub writer: PtyWriter,
}

/// Handle de escritura clonable: teclado, snippets, Multi-Exec y resize lo comparten.
#[derive(Clone)]
pub struct PtyWriter {
    inner: Arc<ChannelWriteHalf<Msg>>,
}

impl PtyWriter {
    pub async fn write(&self, data: impl Into<Bytes>) -> Result<()> {
        self.inner
            .data_bytes(data.into())
            .await
            .map_err(|_| SshError::ChannelClosed)
    }

    pub async fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        self.inner
            .window_change(cols, rows, 0, 0)
            .await
            .map_err(|_| SshError::ChannelClosed)
    }
}

/// Datos públicos de una llave privada, para validarla al importarla en la bóveda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    /// `ssh-ed25519`, `rsa-sha2-512`…
    pub algorithm: String,
    /// `SHA256:...`
    pub fingerprint: String,
    /// Línea para `authorized_keys`.
    pub public_openssh: String,
}

/// Descifra y valida una llave privada (OpenSSH, PKCS#1/#8 PEM). Falla si la passphrase
/// es incorrecta o falta.
pub fn inspect_private_key(pem: &str, passphrase: Option<&str>) -> Result<KeyInfo> {
    let key = decode_secret_key(pem, passphrase)?;
    let public = key.public_key();
    Ok(KeyInfo {
        algorithm: public.algorithm().to_string(),
        fingerprint: public.fingerprint(HashAlg::Sha256).to_string(),
        public_openssh: public.to_openssh().map_err(russh::keys::Error::from)?,
    })
}

/// Genera una llave Ed25519 nueva. Devuelve (privada en formato OpenSSH, datos públicos).
pub fn generate_ed25519(comment: &str) -> Result<(String, KeyInfo)> {
    let mut key =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .map_err(russh::keys::Error::from)?;
    key.set_comment(comment);
    let pem = key
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .map_err(russh::keys::Error::from)?
        .to_string();
    let info = inspect_private_key(&pem, None)?;
    Ok((pem, info))
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn generate_and_inspect_roundtrip() {
        let (pem, info) = generate_ed25519("termx@test").unwrap();
        assert!(pem.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert_eq!(info.algorithm, "ssh-ed25519");
        assert!(info.fingerprint.starts_with("SHA256:"));
        assert!(info.public_openssh.starts_with("ssh-ed25519 "));
        assert_eq!(inspect_private_key(&pem, None).unwrap(), info);
        assert!(inspect_private_key("basura", None).is_err());
    }
}
