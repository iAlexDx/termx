//! # termx-ssh
//!
//! Capa de transporte SSH de TermX. Responsabilidades:
//!
//! * Conectar y autenticar (password o llave Ed25519/RSA/ECDSA) con `russh`.
//! * Capturar el banner `SSH-2.0-...` del servidor (Capa 1 del fingerprinting).
//! * Abrir un canal con PTY + shell y exponerlo como dos extremos desacoplados:
//!   - `PtySession::events`: flujo de salida (`mpsc`, acotado → backpressure natural).
//!   - `PtyWriter`: handle clonable para teclado, pegado, Multi-Exec y redimensionado.
//!
//! Nada aquí bloquea: cada sesión vive en tareas Tokio propias y la UI solo
//! recibe mensajes.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytes::Bytes;
use russh::client::{self, Handle, Msg};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, load_secret_key};
use russh::{ChannelMsg, ChannelWriteHalf, Disconnect, Preferred, cipher, kex};
use tokio::sync::mpsc;

/// Errores de la capa SSH.
#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("error SSH: {0}")]
    Russh(#[from] russh::Error),
    #[error("llave privada inválida: {0}")]
    Key(#[from] russh::keys::Error),
    #[error("autenticación rechazada por el servidor")]
    AuthRejected,
    #[error("la llave del host no coincide con la esperada ({0})")]
    HostKeyMismatch(String),
    #[error("el canal PTY se cerró")]
    ChannelClosed,
}

pub type Result<T> = std::result::Result<T, SshError>;

/// Método de autenticación. En la app real las credenciales salen de la bóveda cifrada
/// (`termx-vault`) y nunca se guardan en texto plano en el perfil de sesión.
#[derive(Clone)]
pub enum SshAuth {
    Password(String),
    PrivateKey {
        path: PathBuf,
        passphrase: Option<String>,
    },
}

impl std::fmt::Debug for SshAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SshAuth::Password(_) => f.write_str("Password(***)"),
            SshAuth::PrivateKey { path, .. } => write!(f, "PrivateKey({})", path.display()),
        }
    }
}

/// Política de verificación de la llave del host.
#[derive(Debug, Clone, Default)]
pub enum HostKeyPolicy {
    /// Solo para la PoC / laboratorio. La app real usa `known_hosts` propio (TOFU).
    #[default]
    AcceptAny,
    /// Huella SHA-256 esperada, formato OpenSSH (`SHA256:...`).
    Pinned(String),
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
        }
    }
}

/// Handler de eventos de russh. Guarda el banner del servidor y la huella de su llave.
struct ClientHandler {
    banner: Arc<OnceLock<String>>,
    host_key: HostKeyPolicy,
    seen_fingerprint: Arc<OnceLock<String>>,
}

impl client::Handler for ClientHandler {
    type Error = SshError;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let fingerprint = match key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => {
                key.fingerprint(HashAlg::Sha256).to_string()
            }
            russh::keys::PublicKeyOrCertificate::Certificate(cert) => {
                cert.public_key().fingerprint(HashAlg::Sha256).to_string()
            }
        };
        let _ = self.seen_fingerprint.set(fingerprint.clone());
        match &self.host_key {
            HostKeyPolicy::AcceptAny => {
                tracing::warn!(%fingerprint, "llave de host aceptada sin verificar (modo PoC)");
                Ok(true)
            }
            HostKeyPolicy::Pinned(expected) if *expected == fingerprint => Ok(true),
            HostKeyPolicy::Pinned(_) => Err(SshError::HostKeyMismatch(fingerprint)),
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
}

/// Conexión SSH autenticada. Puede multiplexar varios canales (PTY, SFTP, túneles).
pub struct SshConnection {
    handle: Handle<ClientHandler>,
    banner: String,
    host_fingerprint: Option<String>,
}

impl SshConnection {
    pub async fn connect(cfg: &SshConfig) -> Result<Self> {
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
        let config = Arc::new(client::Config {
            keepalive_interval: cfg.keepalive,
            nodelay: true, // latencia mínima en sesiones interactivas
            preferred,
            ..Default::default()
        });

        let banner = Arc::new(OnceLock::new());
        let seen_fingerprint = Arc::new(OnceLock::new());
        let handler = ClientHandler {
            banner: banner.clone(),
            host_key: cfg.host_key.clone(),
            seen_fingerprint: seen_fingerprint.clone(),
        };

        let mut handle = client::connect(config, (cfg.host.as_str(), cfg.port), handler).await?;

        let auth = match &cfg.auth {
            SshAuth::Password(pw) => handle.authenticate_password(&cfg.user, pw).await?,
            SshAuth::PrivateKey { path, passphrase } => {
                let key = load_secret_key(path, passphrase.as_deref())?;
                let hash = handle.best_supported_rsa_hash().await?.flatten();
                handle
                    .authenticate_publickey(
                        &cfg.user,
                        PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                    )
                    .await?
            }
        };
        if !auth.success() {
            return Err(SshError::AuthRejected);
        }

        Ok(Self {
            handle,
            banner: banner.get().cloned().unwrap_or_default(),
            host_fingerprint: seen_fingerprint.get().cloned(),
        })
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
            while let Some(msg) = read_half.wait().await {
                let event = match msg {
                    ChannelMsg::Data { data } => PtyEvent::Data(data),
                    // stderr (ext = 1) se muestra igual en un terminal.
                    ChannelMsg::ExtendedData { data, .. } => PtyEvent::Data(data),
                    ChannelMsg::ExitStatus { exit_status: code } => {
                        exit_status = Some(code);
                        continue;
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => continue,
                };
                if tx.send(event).await.is_err() {
                    break; // la UI cerró la sesión
                }
            }
            let _ = tx.send(PtyEvent::Closed { exit_status }).await;
        });

        Ok(PtySession {
            events: rx,
            writer: PtyWriter {
                inner: Arc::new(write_half),
            },
        })
    }

    pub async fn disconnect(&self) -> Result<()> {
        self.handle
            .disconnect(Disconnect::ByApplication, "bye", "es")
            .await?;
        Ok(())
    }
}

/// Evento de salida del PTY.
#[derive(Debug, Clone)]
pub enum PtyEvent {
    Data(Bytes),
    Closed { exit_status: Option<u32> },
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
