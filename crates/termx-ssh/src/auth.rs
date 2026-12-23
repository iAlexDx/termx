//! Autenticación SSH: contraseña, llave, certificado, agente y llave física (FIDO2), con
//! los pasos extra que pida el servidor (código de doble factor, segunda credencial).
//!
//! ```text
//! none ─► métodos que ofrece ─► primer factor (SshAuth) ─► éxito
//!                                      │ éxito parcial
//!                                      └─► keyboard-interactive / password ─► …
//! ```
//!
//! Lo que solo sabe el usuario (el código, el PIN) se pide por [`AuthInteraction`]; la firma
//! de la llave física, por [`SecurityKey`]. Este crate no sabe nada de la UI ni de USB.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use russh::client::{AuthResult, Handle, Handler, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::ssh_key::private::KeypairData;
use russh::keys::{
    Certificate, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, decode_secret_key,
    load_secret_key,
};
use russh::{MethodKind, MethodSet};

use crate::{Result, SshAuth, SshConfig, SshError};

/// Pasos de autenticación encadenados que se aceptan de un servidor.
const MAX_STEPS: usize = 6;
/// Rondas de preguntas dentro de un mismo `keyboard-interactive`.
const MAX_ROUNDS: usize = 20;
/// Intentos de PIN por conexión: las llaves se bloquean a los pocos fallos.
const MAX_PIN_TRIES: usize = 2;

/// Qué se le pide al usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionKind {
    /// Preguntas del servidor (`keyboard-interactive`), con su propio texto.
    Server,
    /// El servidor pide además la contraseña de la cuenta.
    Password,
    /// PIN de la llave física.
    SecurityKeyPin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthField {
    pub prompt: String,
    /// `false` = no mostrar lo que se escribe.
    pub echo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthQuestion {
    pub kind: QuestionKind,
    pub user: String,
    pub host: String,
    pub port: u16,
    /// Texto del servidor; vacíos casi siempre.
    pub title: String,
    pub instructions: String,
    pub fields: Vec<AuthField>,
    /// La respuesta anterior no sirvió (PIN).
    pub retry: bool,
}

/// Preguntas al usuario durante la autenticación. La app lo implementa con diálogos.
#[async_trait::async_trait]
pub trait AuthInteraction: Send + Sync + 'static {
    /// Una respuesta por campo, en orden. `None` = el usuario canceló.
    async fn ask(&self, question: AuthQuestion) -> Option<Vec<String>>;
    /// `true`: hay que tocar la llave física ahora. `false`: ya no hace falta.
    fn touch(&self, host: &str, waiting: bool);
}

/// Firma pedida a una llave física.
#[derive(Debug, Clone)]
pub struct SecurityKeyRequest {
    /// `ssh:` salvo que la llave se creara con otra aplicación.
    pub application: String,
    pub key_handle: Vec<u8>,
    /// Lo que hay que firmar, sin resumir.
    pub message: Vec<u8>,
    pub pin: Option<String>,
    /// La credencial exige verificar a la persona (PIN o huella), no solo el toque.
    pub verify_user: bool,
}

/// Lo que devuelve la llave física.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityKeySignature {
    pub flags: u8,
    pub counter: u32,
    /// Ed25519: 64 bytes. ECDSA P-256: DER, tal como lo entrega FIDO2.
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecurityKeyError {
    #[error("no hay ninguna llave física conectada")]
    NoDevice,
    #[error("la llave física conectada no es la de esta credencial")]
    WrongDevice,
    #[error("no se tocó la llave física a tiempo")]
    Timeout,
    #[error("la llave física pide su PIN")]
    PinRequired,
    #[error("PIN de la llave física incorrecto")]
    PinInvalid,
    #[error("la llave física está bloqueada por demasiados PIN incorrectos")]
    PinBlocked,
    #[error("operación cancelada en la llave física")]
    Cancelled,
    #[error("llave física: {0}")]
    Other(String),
}

/// Acceso a la llave física. Bloquea mientras espera el toque: se llama en `spawn_blocking`.
pub trait SecurityKey: Send + Sync + 'static {
    fn sign(
        &self,
        request: &SecurityKeyRequest,
    ) -> std::result::Result<SecurityKeySignature, SecurityKeyError>;
    /// El sistema operativo pide el PIN con su propia ventana (Windows).
    fn asks_pin_itself(&self) -> bool {
        false
    }
}

/// Lo que la app aporta a la autenticación. Sin ellos solo funcionan los métodos que no
/// necesitan a nadie delante.
#[derive(Clone, Default)]
pub struct AuthHooks {
    pub interaction: Option<Arc<dyn AuthInteraction>>,
    pub security_key: Option<Arc<dyn SecurityKey>>,
}

impl std::fmt::Debug for AuthHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthHooks")
            .field("interaction", &self.interaction.is_some())
            .field("security_key", &self.security_key.is_some())
            .finish()
    }
}

/// Resultado de un paso.
enum Step {
    Done,
    /// Aceptado, pero falta otro método de estos.
    Partial(MethodSet),
    Rejected(MethodSet),
}

impl From<AuthResult> for Step {
    fn from(r: AuthResult) -> Self {
        match r {
            AuthResult::Success => Step::Done,
            AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            } => Step::Partial(remaining_methods),
            AuthResult::Failure {
                remaining_methods, ..
            } => Step::Rejected(remaining_methods),
        }
    }
}

/// Autentica la conexión recién abierta según `cfg.auth`.
pub(crate) async fn authenticate<H: Handler>(handle: &mut Handle<H>, cfg: &SshConfig) -> Result<()>
where
    SshError: From<H::Error>,
{
    let password = match &cfg.auth {
        SshAuth::Password(p) => Some(p.clone()),
        _ => None,
    };
    let mut run = Run {
        handle,
        cfg,
        password,
    };
    // Como OpenSSH: `none` no cuenta como intento fallido y dice qué métodos hay.
    let mut step = match Step::from(run.handle.authenticate_none(&cfg.user).await?) {
        Step::Done => return Ok(()),
        Step::Partial(m) | Step::Rejected(m) => run.first_factor(m).await?,
    };
    for _ in 0..MAX_STEPS {
        step = match step {
            Step::Done => return Ok(()),
            Step::Rejected(_) => return Err(SshError::AuthRejected),
            Step::Partial(methods) => run.next_factor(methods).await?,
        };
    }
    Err(SshError::AuthRejected)
}

struct Run<'a, H: Handler> {
    handle: &'a mut Handle<H>,
    cfg: &'a SshConfig,
    /// Contraseña guardada o escrita. Se usa una vez: si no sirve, no se repite.
    password: Option<String>,
}

impl<H: Handler> Run<'_, H>
where
    SshError: From<H::Error>,
{
    async fn first_factor(&mut self, methods: MethodSet) -> Result<Step> {
        match &self.cfg.auth {
            SshAuth::Password(_) => self.password_step(methods).await,
            SshAuth::PrivateKey {
                path,
                passphrase,
                certificate,
            } => {
                let key = load_secret_key(path, passphrase.as_deref())?;
                let cert = match certificate {
                    Some(c) => Some(read_certificate(c, &key)?),
                    None => sibling_certificate(path, &key),
                };
                self.key_step(key, cert).await
            }
            SshAuth::PrivateKeyPem {
                pem,
                passphrase,
                certificate,
            } => {
                let key = decode_secret_key(pem, passphrase.as_deref())?;
                let cert = certificate
                    .as_deref()
                    .map(|c| parse_certificate(c, &key))
                    .transpose()?;
                self.key_step(key, cert).await
            }
            SshAuth::Agent {
                socket,
                fingerprint,
            } => {
                self.agent_step(socket.as_deref(), fingerprint.as_deref())
                    .await
            }
        }
    }

    /// El servidor aceptó lo anterior y quiere otra cosa más.
    async fn next_factor(&mut self, methods: MethodSet) -> Result<Step> {
        if methods.contains(&MethodKind::KeyboardInteractive) {
            return self.interactive_step().await;
        }
        if methods.contains(&MethodKind::Password) {
            let password = match self.password.take() {
                Some(p) => p,
                None => self
                    .ask(QuestionKind::Password, "", "", vec![hidden("")], false)
                    .await?
                    .remove(0),
            };
            return Ok(self
                .handle
                .authenticate_password(&self.cfg.user, password)
                .await?
                .into());
        }
        let wanted: Vec<String> = methods.iter().map(|m| <&str>::from(m).into()).collect();
        Err(SshError::MoreAuthRequired(wanted.join(", ")))
    }

    /// Con contraseña. Si el servidor ofrece `keyboard-interactive` se prefiere, como hace
    /// OpenSSH: es la única vía por la que puede pedir después el código de doble factor.
    async fn password_step(&mut self, methods: MethodSet) -> Result<Step> {
        let interactive = methods.contains(&MethodKind::KeyboardInteractive);
        let direct = methods.contains(&MethodKind::Password) || !interactive;
        if interactive && (self.cfg.hooks.interaction.is_some() || !direct) {
            let step = self.interactive_step().await?;
            // El servidor no llegó a pedir la contraseña: queda el método clásico.
            if !matches!(step, Step::Rejected(_)) || !direct || self.password.is_none() {
                return Ok(step);
            }
        }
        let Some(password) = self.password.take() else {
            return Ok(Step::Rejected(methods));
        };
        Ok(self
            .handle
            .authenticate_password(&self.cfg.user, password)
            .await?
            .into())
    }

    async fn interactive_step(&mut self) -> Result<Step> {
        use KeyboardInteractiveAuthResponse as R;
        let mut reply = self
            .handle
            .authenticate_keyboard_interactive_start(&self.cfg.user, None::<String>)
            .await?;
        for _ in 0..MAX_ROUNDS {
            match reply {
                R::Success => return Ok(Step::Done),
                R::Failure {
                    remaining_methods,
                    partial_success: true,
                } => return Ok(Step::Partial(remaining_methods)),
                R::Failure {
                    remaining_methods, ..
                } => return Ok(Step::Rejected(remaining_methods)),
                R::InfoRequest {
                    name,
                    instructions,
                    prompts,
                } => {
                    // Lo que se pueda contestar con la contraseña ya conocida no se pregunta.
                    let mut answers: Vec<Option<String>> = prompts
                        .iter()
                        .map(|p| {
                            if !p.echo && asks_password(&p.prompt) {
                                self.password.take()
                            } else {
                                None
                            }
                        })
                        .collect();
                    let missing: Vec<AuthField> = prompts
                        .iter()
                        .zip(&answers)
                        .filter(|(_, a)| a.is_none())
                        .map(|(p, _)| AuthField {
                            prompt: p.prompt.clone(),
                            echo: p.echo,
                        })
                        .collect();
                    if !missing.is_empty() {
                        let given = self
                            .ask(QuestionKind::Server, &name, &instructions, missing, false)
                            .await?;
                        let mut given = given.into_iter();
                        for slot in answers.iter_mut().filter(|a| a.is_none()) {
                            *slot = given.next();
                        }
                    }
                    let answers = answers.into_iter().map(Option::unwrap_or_default).collect();
                    reply = self
                        .handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await?;
                }
            }
        }
        Err(SshError::AuthRejected)
    }

    /// Con llave privada: primero el certificado, si hay, y luego la llave sola.
    async fn key_step(&mut self, key: PrivateKey, cert: Option<Certificate>) -> Result<Step> {
        if let Some(cert) = cert {
            let expired = is_expired(&cert);
            let step = self.sign_in(&key, Some(cert)).await?;
            if !matches!(step, Step::Rejected(_)) || self.handle.is_closed() {
                return Ok(step);
            }
            let step = self.sign_in(&key, None).await?;
            if expired && matches!(step, Step::Rejected(_)) {
                return Err(SshError::CertificateExpired);
            }
            return Ok(step);
        }
        self.sign_in(&key, None).await
    }

    async fn sign_in(&mut self, key: &PrivateKey, cert: Option<Certificate>) -> Result<Step> {
        let user = &self.cfg.user;
        if let Some(sk) = SkCredential::from_key(key) {
            let mut signer = SkSigner { cfg: self.cfg, sk };
            return Ok(match cert {
                Some(cert) => {
                    self.handle
                        .authenticate_certificate_with(user, cert, None, &mut signer)
                        .await?
                }
                None => {
                    self.handle
                        .authenticate_publickey_with(
                            user,
                            key.public_key().clone(),
                            None,
                            &mut signer,
                        )
                        .await?
                }
            }
            .into());
        }
        let hash = self.rsa_hash().await?;
        let key = PrivateKeyWithHashAlg::new(Arc::new(key.clone()), hash);
        Ok(match cert {
            Some(cert) => {
                self.handle
                    .authenticate_openssh_cert(user, key, cert)
                    .await?
            }
            None => self.handle.authenticate_publickey(user, key).await?,
        }
        .into())
    }

    /// RSA: negociar rsa-sha2-256/512 si el servidor lo anuncia (SHA-1 solo como último recurso).
    async fn rsa_hash(&self) -> Result<Option<HashAlg>> {
        Ok(self.handle.best_supported_rsa_hash().await?.flatten())
    }

    /// Prueba las llaves del agente en orden, o solo la elegida.
    async fn agent_step(
        &mut self,
        socket: Option<&str>,
        fingerprint: Option<&str>,
    ) -> Result<Step> {
        let mut agent = connect_agent(socket).await?;
        let mut identities = agent
            .request_identities()
            .await
            .map_err(|e| SshError::AgentUnavailable(e.to_string()))?;
        if let Some(fp) = fingerprint {
            identities.retain(|i| fingerprint_of(i) == fp);
        }
        if identities.is_empty() {
            return Err(SshError::AgentEmpty);
        }
        let hash = self.rsa_hash().await?;
        let mut last = MethodSet::empty();
        let mut tried = 0;
        for identity in identities {
            let _touch = is_security_key(&identity.public_key())
                .then(|| TouchNotice::start(self.cfg))
                .flatten();
            let user = &self.cfg.user;
            let result = match &identity {
                AgentIdentity::PublicKey { key, .. } => {
                    self.handle
                        .authenticate_publickey_with(user, key.clone(), hash, &mut agent)
                        .await
                }
                AgentIdentity::Certificate { certificate, .. } => {
                    self.handle
                        .authenticate_certificate_with(user, certificate.clone(), hash, &mut agent)
                        .await
                }
            };
            tried += 1;
            match result.map(Step::from) {
                Ok(Step::Rejected(methods)) => last = methods,
                Ok(step) => return Ok(step),
                // El agente no quiso firmar con esta (bloqueada, sin confirmar): la siguiente.
                Err(e) => tracing::warn!(error = %e, "el agente no firmó"),
            }
            if self.handle.is_closed() {
                // Cada llave probada cuenta como intento y el servidor cortó.
                return Err(SshError::AgentTooManyKeys(tried));
            }
        }
        Ok(Step::Rejected(last))
    }

    async fn ask(
        &self,
        kind: QuestionKind,
        title: &str,
        instructions: &str,
        fields: Vec<AuthField>,
        retry: bool,
    ) -> Result<Vec<String>> {
        ask(self.cfg, kind, title, instructions, fields, retry).await
    }
}

async fn ask(
    cfg: &SshConfig,
    kind: QuestionKind,
    title: &str,
    instructions: &str,
    fields: Vec<AuthField>,
    retry: bool,
) -> Result<Vec<String>> {
    let Some(ui) = &cfg.hooks.interaction else {
        return Err(SshError::AuthRejected);
    };
    let count = fields.len();
    let mut answers = ui
        .ask(AuthQuestion {
            kind,
            user: cfg.user.clone(),
            host: cfg.host.clone(),
            port: cfg.port,
            title: title.trim().into(),
            instructions: instructions.trim().into(),
            fields,
            retry,
        })
        .await
        .ok_or(SshError::AuthCancelled)?;
    answers.resize(count, String::new());
    Ok(answers)
}

fn hidden(prompt: &str) -> AuthField {
    AuthField {
        prompt: prompt.into(),
        echo: false,
    }
}

/// `true` si el servidor pide la contraseña de la cuenta y no un código, una contraseña de
/// un solo uso ni una contraseña nueva (caducada).
fn asks_password(prompt: &str) -> bool {
    const PASSWORD: [&str; 9] = [
        "password",
        "passwort",
        "contraseña",
        "clave",
        "senha",
        "mot de passe",
        "пароль",
        "密码",
        "パスワード",
    ];
    const OTHER: [&str; 16] = [
        "one-time", "one time", "otp", "token", "code", "código", "codigo", "verif", "2fa", "mfa",
        "factor", "passcode", "new ", "nueva", "retype", "again",
    ];
    let p = prompt.to_lowercase();
    PASSWORD.iter().any(|w| p.contains(w)) && !OTHER.iter().any(|w| p.contains(w))
}

// ─────────────────────────────── Certificados ───────────────────────────────

/// Lee un certificado OpenSSH (`…-cert.pub`) y comprueba que sea el de esta llave.
fn parse_certificate(text: &str, key: &PrivateKey) -> Result<Certificate> {
    let cert = Certificate::from_openssh(text.trim())
        .map_err(|e| SshError::BadCertificate(e.to_string()))?;
    if cert.public_key() != key.public_key().key_data() {
        return Err(SshError::BadCertificate("es de otra llave".into()));
    }
    Ok(cert)
}

fn read_certificate(path: &Path, key: &PrivateKey) -> Result<Certificate> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| SshError::BadCertificate(format!("{}: {e}", path.display())))?;
    parse_certificate(&text, key)
}

/// `id_ed25519` → `id_ed25519-cert.pub`, si existe y sirve (igual que `ssh`).
fn sibling_certificate(key_path: &Path, key: &PrivateKey) -> Option<Certificate> {
    let mut name = key_path.file_name()?.to_os_string();
    name.push("-cert.pub");
    let path: PathBuf = key_path.with_file_name(name);
    if !path.exists() {
        return None;
    }
    read_certificate(&path, key)
        .inspect_err(|e| tracing::warn!(error = %e, "certificado ignorado"))
        .ok()
}

fn is_expired(cert: &Certificate) -> bool {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .is_ok_and(|now| now.as_secs() >= cert.valid_before())
}

/// Datos de un certificado, para validarlo y mostrarlo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateInfo {
    pub key_id: String,
    /// Usuarios para los que vale; vacío = cualquiera.
    pub principals: Vec<String>,
    /// Segundos Unix. `None` = no caduca.
    pub valid_before: Option<u64>,
}

/// Comprueba que `certificate` corresponde a la llave privada.
pub fn inspect_certificate(
    certificate: &str,
    pem: &str,
    passphrase: Option<&str>,
) -> Result<CertificateInfo> {
    let key = decode_secret_key(pem, passphrase)?;
    let cert = parse_certificate(certificate, &key)?;
    Ok(CertificateInfo {
        key_id: cert.key_id().into(),
        principals: cert.valid_principals().to_vec(),
        valid_before: (cert.valid_before() != u64::MAX).then(|| cert.valid_before()),
    })
}

// ─────────────────────────────── Agente ───────────────────────────────

type DynAgent = AgentClient<Box<dyn AgentStream + Send + Unpin + 'static>>;

/// Llave que ofrece el agente, para elegirla en el editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentKey {
    pub algorithm: String,
    pub fingerprint: String,
    pub comment: String,
    pub certificate: bool,
}

/// Llaves que tiene cargadas el agente.
pub async fn agent_keys(socket: Option<&str>) -> Result<Vec<AgentKey>> {
    let identities = connect_agent(socket)
        .await?
        .request_identities()
        .await
        .map_err(|e| SshError::AgentUnavailable(e.to_string()))?;
    Ok(identities
        .iter()
        .map(|i| AgentKey {
            algorithm: i.public_key().algorithm().to_string(),
            fingerprint: fingerprint_of(i),
            comment: i.comment().to_string(),
            certificate: matches!(i, AgentIdentity::Certificate { .. }),
        })
        .collect())
}

fn fingerprint_of(identity: &AgentIdentity) -> String {
    identity
        .public_key()
        .fingerprint(HashAlg::Sha256)
        .to_string()
}

/// `socket`: ruta del socket (o tubería en Windows) de otro agente, p. ej. 1Password.
#[cfg(unix)]
async fn connect_agent(socket: Option<&str>) -> Result<DynAgent> {
    let path = match socket {
        Some(s) => s.to_string(),
        None => std::env::var("SSH_AUTH_SOCK")
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SshError::AgentUnavailable("SSH_AUTH_SOCK no está definida".into()))?,
    };
    AgentClient::connect_uds(&path)
        .await
        .map(AgentClient::dynamic)
        .map_err(|e| SshError::AgentUnavailable(format!("{path}: {e}")))
}

/// En Windows: el agente de OpenSSH (servicio `ssh-agent`) y, si no responde, Pageant.
#[cfg(windows)]
async fn connect_agent(socket: Option<&str>) -> Result<DynAgent> {
    let pipe = socket.unwrap_or(r"\\.\pipe\openssh-ssh-agent");
    let error = match AgentClient::connect_named_pipe(pipe).await {
        Ok(agent) => return Ok(agent.dynamic()),
        Err(e) => SshError::AgentUnavailable(format!("{pipe}: {e}")),
    };
    if socket.is_some() {
        return Err(error);
    }
    match AgentClient::connect_pageant().await {
        Ok(agent) => Ok(agent.dynamic()),
        Err(_) => Err(error),
    }
}

// ─────────────────────────────── Llave física ───────────────────────────────

fn is_security_key(key: &PublicKey) -> bool {
    key.algorithm().as_str().starts_with("sk-")
}

/// Aviso de "toca la llave" mientras viva.
struct TouchNotice<'a> {
    ui: &'a dyn AuthInteraction,
    host: &'a str,
}

impl<'a> TouchNotice<'a> {
    fn start(cfg: &'a SshConfig) -> Option<Self> {
        let ui = cfg.hooks.interaction.as_deref()?;
        ui.touch(&cfg.host, true);
        Some(Self {
            ui,
            host: &cfg.host,
        })
    }
}

impl Drop for TouchNotice<'_> {
    fn drop(&mut self) {
        self.ui.touch(self.host, false);
    }
}

/// Lo que guarda el archivo de una llave `ed25519-sk` / `ecdsa-sk`: no es un secreto, sino
/// la referencia con la que la llave física encuentra el suyo.
struct SkCredential {
    algorithm: &'static str,
    ecdsa: bool,
    application: String,
    key_handle: Vec<u8>,
    /// Creada con `-O verify-required`: cada firma necesita el PIN.
    needs_pin: bool,
}

impl SkCredential {
    fn from_key(key: &PrivateKey) -> Option<Self> {
        const VERIFY_REQUIRED: u8 = 0x04;
        match key.key_data() {
            KeypairData::SkEd25519(k) => Some(Self {
                algorithm: "sk-ssh-ed25519@openssh.com",
                ecdsa: false,
                application: k.public().application().into(),
                key_handle: k.key_handle().to_vec(),
                needs_pin: k.flags() & VERIFY_REQUIRED != 0,
            }),
            KeypairData::SkEcdsaSha2NistP256(k) => Some(Self {
                algorithm: "sk-ecdsa-sha2-nistp256@openssh.com",
                ecdsa: true,
                application: k.public().application().into(),
                key_handle: k.key_handle().to_vec(),
                needs_pin: k.flags() & VERIFY_REQUIRED != 0,
            }),
            _ => None,
        }
    }
}

struct SkSigner<'a> {
    cfg: &'a SshConfig,
    sk: SkCredential,
}

impl SkSigner<'_> {
    async fn sign(&self, message: Vec<u8>) -> Result<SecurityKeySignature> {
        let device = self
            .cfg
            .hooks
            .security_key
            .clone()
            .ok_or(SshError::SecurityKey(SecurityKeyError::NoDevice))?;
        let mut need_pin = self.sk.needs_pin && !device.asks_pin_itself();
        let mut tries = 0;
        loop {
            let pin = if need_pin {
                let mut answers = ask(
                    self.cfg,
                    QuestionKind::SecurityKeyPin,
                    "",
                    "",
                    vec![hidden("")],
                    tries > 0,
                )
                .await?;
                tries += 1;
                Some(answers.remove(0))
            } else {
                None
            };
            let request = SecurityKeyRequest {
                application: self.sk.application.clone(),
                key_handle: self.sk.key_handle.clone(),
                message: message.clone(),
                pin,
                verify_user: self.sk.needs_pin,
            };
            let device = device.clone();
            let result = {
                let _touch = TouchNotice::start(self.cfg);
                tokio::task::spawn_blocking(move || device.sign(&request))
                    .await
                    .unwrap_or_else(|e| Err(SecurityKeyError::Other(e.to_string())))
            };
            match result {
                Ok(signature) => return Ok(signature),
                Err(SecurityKeyError::PinRequired) if !need_pin => need_pin = true,
                Err(SecurityKeyError::PinInvalid) if tries < MAX_PIN_TRIES => {}
                Err(e) => return Err(SshError::SecurityKey(e)),
            }
        }
    }
}

impl russh::Signer for SkSigner<'_> {
    type Error = SshError;

    async fn auth_sign(
        &mut self,
        _key: &AgentIdentity,
        _hash_alg: Option<HashAlg>,
        to_sign: Vec<u8>,
    ) -> Result<Vec<u8>> {
        let signed = self.sign(to_sign.clone()).await?;
        let blob = sk_signature_blob(self.sk.algorithm, self.sk.ecdsa, &signed)?;
        let mut out = to_sign;
        put_string(&mut out, &blob);
        Ok(out)
    }
}

/// Firma en el formato de OpenSSH (PROTOCOL.u2f): algoritmo, firma, flags y contador.
fn sk_signature_blob(algorithm: &str, ecdsa: bool, s: &SecurityKeySignature) -> Result<Vec<u8>> {
    let mut blob = Vec::with_capacity(128);
    put_string(&mut blob, algorithm.as_bytes());
    if ecdsa {
        let (r, s) = parse_der_signature(&s.signature).ok_or_else(|| {
            SshError::SecurityKey(SecurityKeyError::Other("firma ilegible".into()))
        })?;
        let mut inner = Vec::with_capacity(80);
        // Un INTEGER de DER y un mpint de SSH codifican igual sus bytes.
        put_string(&mut inner, r);
        put_string(&mut inner, s);
        put_string(&mut blob, &inner);
    } else {
        put_string(&mut blob, &s.signature);
    }
    blob.push(s.flags);
    blob.extend_from_slice(&s.counter.to_be_bytes());
    Ok(blob)
}

fn put_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// `SEQUENCE { INTEGER r, INTEGER s }` de P-256: siempre cabe en longitudes de un byte.
fn parse_der_signature(der: &[u8]) -> Option<(&[u8], &[u8])> {
    fn tlv(tag: u8, data: &[u8]) -> Option<(&[u8], &[u8])> {
        let (&[t, len], rest) = data.split_first_chunk::<2>()?;
        (t == tag && len < 0x80 && len > 0 && rest.len() >= len.into())
            .then(|| rest.split_at(len.into()))
    }
    let (body, rest) = tlv(0x30, der)?;
    let (r, body) = tlv(0x02, body)?;
    let (s, body) = tlv(0x02, body)?;
    (rest.is_empty() && body.is_empty()).then_some((r, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_account_password_is_answered_automatically() {
        for p in [
            "Password: ",
            "(alex@10.0.0.1) Password:",
            "Contraseña: ",
            "密码：",
        ] {
            assert!(asks_password(p), "{p}");
        }
        for p in [
            "Verification code: ",
            "One-time password (OATH) for `alex': ",
            "Enter PASSCODE: ",
            "New password: ",
            "Retype password: ",
            "Password + token: ",
            "Código de verificación: ",
        ] {
            assert!(!asks_password(p), "{p}");
        }
    }

    #[test]
    fn der_signature_parses_and_rejects_garbage() {
        let der = [0x30, 8, 2, 2, 0, 0x90, 2, 2, 1, 2];
        assert_eq!(
            parse_der_signature(&der),
            Some((&[0u8, 0x90][..], &[1u8, 2][..]))
        );
        assert_eq!(parse_der_signature(&der[..9]), None);
        assert_eq!(parse_der_signature(&[0x30, 0x80, 1]), None);
        assert_eq!(parse_der_signature(&[]), None);
    }
}
