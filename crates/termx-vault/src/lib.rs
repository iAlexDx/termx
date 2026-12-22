//! # termx-vault
//!
//! Bóveda local de TermX para contraseñas y llaves privadas SSH.
//!
//! * **Derivación de clave:** Argon2id (por defecto 64 MiB, 3 pasadas, 1 hilo) con sal
//!   aleatoria de 16 bytes. La contraseña maestra nunca se guarda.
//! * **Cifrado:** AES-256-GCM sobre todo el contenido, con nonce aleatorio de 96 bits
//!   nuevo en cada guardado. Los parámetros del archivo (versión, KDF, sal) van como
//!   *associated data*: si alguien los altera, el descifrado falla.
//! * **Memoria:** clave derivada y secretos en `Zeroizing`, que se borran al soltarlos.
//!   Bloquear la bóveda = soltar el valor [`Vault`].
//! * **Disco:** escritura atómica (temporal + `rename`), permisos `0600` en Unix.
//!
//! Derivar la clave tarda a propósito (≈0,3–1 s): la app llama a [`Vault::create`],
//! [`Vault::open`] y [`Vault::change_master_password`] desde `spawn_blocking`.
//!
//! ```text
//! archivo JSON ─ { format, version, kdf{algorithm, memory_kib, iterations, parallelism, salt},
//!                  cipher, nonce, ciphertext }
//! ciphertext   ─ AES-256-GCM(clave = Argon2id(maestra, sal), aad = cabecera) de
//!                { credentials: [ { id, label, username, secret, created_at, updated_at } ] }
//! ```

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const FORMAT: &str = "termx-vault";
const VERSION: u32 = 1;
pub(crate) const CIPHER: &str = "aes-256-gcm";
pub(crate) const SALT_LEN: usize = 16;
pub(crate) const NONCE_LEN: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("contraseña maestra incorrecta o bóveda dañada")]
    WrongPassword,
    #[error("la bóveda ya existe en {0}")]
    AlreadyExists(PathBuf),
    #[error("no hay bóveda en {0}")]
    NotFound(PathBuf),
    #[error("formato de bóveda no soportado: {0}")]
    Unsupported(String),
    #[error("la contraseña maestra no puede estar vacía")]
    EmptyPassword,
    #[error("credencial no encontrada: {0}")]
    NoSuchCredential(String),
    #[error("la credencial no es una llave")]
    NotAKey,
    #[error("parámetros de derivación inválidos: {0}")]
    Kdf(String),
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("archivo de bóveda ilegible: {0}")]
    Corrupt(String),
    #[error("no es una exportación de TermX")]
    NotAnExport,
}

pub type Result<T> = std::result::Result<T, VaultError>;

/// Coste de Argon2id. Los valores por defecto superan la recomendación de OWASP (19 MiB, t=2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            memory_kib: 64 * 1024,
            iterations: 3,
            parallelism: 1,
        }
    }
}

impl KdfParams {
    /// Solo para tests: rápido e inseguro.
    pub fn fast_insecure() -> Self {
        Self {
            memory_kib: 64,
            iterations: 1,
            parallelism: 1,
        }
    }
}

/// Secreto guardado. `Debug` nunca muestra el contenido.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Secret {
    Password {
        password: Zeroizing<String>,
    },
    /// Llave privada en formato OpenSSH o PEM, tal como se importó.
    PrivateKey {
        pem: Zeroizing<String>,
        passphrase: Option<Zeroizing<String>>,
        /// Certificado OpenSSH de esta llave (público).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        certificate: Option<String>,
    },
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Secret::Password { .. } => "Password(***)",
            Secret::PrivateKey { .. } => "PrivateKey(***)",
        })
    }
}

impl Secret {
    pub fn password(p: impl Into<String>) -> Self {
        Secret::Password {
            password: Zeroizing::new(p.into()),
        }
    }

    pub fn private_key(pem: impl Into<String>, passphrase: Option<String>) -> Self {
        Secret::PrivateKey {
            pem: Zeroizing::new(pem.into()),
            passphrase: passphrase.filter(|p| !p.is_empty()).map(Zeroizing::new),
            certificate: None,
        }
    }

    /// Añade el certificado a una llave; en una contraseña no hace nada.
    pub fn with_certificate(mut self, value: Option<String>) -> Self {
        if let Secret::PrivateKey { certificate, .. } = &mut self {
            *certificate = value;
        }
        self
    }

    pub fn kind(&self) -> SecretKind {
        match self {
            Secret::Password { .. } => SecretKind::Password,
            Secret::PrivateKey { .. } => SecretKind::PrivateKey,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    Password,
    PrivateKey,
}

/// Credencial completa (con secreto). Solo sale del proceso Rust hacia russh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credential {
    pub id: String,
    pub label: String,
    /// Usuario sugerido; el perfil de sesión puede sobrescribirlo.
    pub username: Option<String>,
    /// Texto libre para la UI, p. ej. `ssh-ed25519 SHA256:…` de una llave.
    #[serde(default)]
    pub note: Option<String>,
    pub secret: Secret,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Lo que puede ver la UI: todo menos el secreto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialMeta {
    pub id: String,
    pub label: String,
    pub username: Option<String>,
    pub note: Option<String>,
    pub kind: SecretKind,
    /// La llave tiene un certificado guardado.
    #[serde(default)]
    pub certificate: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

impl From<&Credential> for CredentialMeta {
    fn from(c: &Credential) -> Self {
        Self {
            id: c.id.clone(),
            label: c.label.clone(),
            username: c.username.clone(),
            note: c.note.clone(),
            kind: c.secret.kind(),
            certificate: matches!(
                &c.secret,
                Secret::PrivateKey {
                    certificate: Some(_),
                    ..
                }
            ),
            created_at: c.created_at,
            updated_at: c.updated_at,
        }
    }
}

/// Datos de una credencial nueva o editada.
#[derive(Debug, Clone)]
pub struct CredentialInput {
    pub label: String,
    pub username: Option<String>,
    pub note: Option<String>,
    pub secret: Secret,
}

#[derive(Serialize, Deserialize)]
struct KdfHeader {
    algorithm: String,
    #[serde(flatten)]
    params: KdfParams,
    salt: String,
}

#[derive(Serialize, Deserialize)]
struct VaultFile {
    format: String,
    version: u32,
    kdf: KdfHeader,
    cipher: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Contents {
    pub(crate) credentials: Vec<Credential>,
}

/// Bóveda desbloqueada. Soltarla la bloquea (la clave se borra de memoria).
pub struct Vault {
    path: PathBuf,
    params: KdfParams,
    salt: [u8; SALT_LEN],
    key: Zeroizing<[u8; 32]>,
    pub(crate) credentials: BTreeMap<String, Credential>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("credentials", &self.credentials.len())
            .finish_non_exhaustive()
    }
}

impl Vault {
    pub fn exists(path: &Path) -> bool {
        path.is_file()
    }

    /// Crea una bóveda vacía y la guarda. Falla si ya existe.
    pub fn create(path: impl Into<PathBuf>, master: &str, params: KdfParams) -> Result<Self> {
        let path = path.into();
        if master.is_empty() {
            return Err(VaultError::EmptyPassword);
        }
        if path.exists() {
            return Err(VaultError::AlreadyExists(path));
        }
        let salt = random_bytes::<SALT_LEN>();
        let key = derive_key(master, &salt, params)?;
        let vault = Self {
            path,
            params,
            salt,
            key,
            credentials: BTreeMap::new(),
        };
        vault.save()?;
        Ok(vault)
    }

    /// Descifra la bóveda con la contraseña maestra.
    pub fn open(path: impl Into<PathBuf>, master: &str) -> Result<Self> {
        let path = path.into();
        let raw = match std::fs::read(&path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(VaultError::NotFound(path));
            }
            Err(e) => return Err(e.into()),
        };
        let file: VaultFile =
            serde_json::from_slice(&raw).map_err(|e| VaultError::Corrupt(e.to_string()))?;
        if file.format != FORMAT || file.version != VERSION {
            return Err(VaultError::Unsupported(format!(
                "{} v{}",
                file.format, file.version
            )));
        }
        if file.kdf.algorithm != "argon2id" || file.cipher != CIPHER {
            return Err(VaultError::Unsupported(format!(
                "{} / {}",
                file.kdf.algorithm, file.cipher
            )));
        }
        let salt: [u8; SALT_LEN] = decode_fixed(&file.kdf.salt)?;
        let nonce: [u8; NONCE_LEN] = decode_fixed(&file.nonce)?;
        let ciphertext = B64
            .decode(&file.ciphertext)
            .map_err(|e| VaultError::Corrupt(e.to_string()))?;
        let params = file.kdf.params;
        let key = derive_key(master, &salt, params)?;
        let aad = header_aad(params, &salt);
        let plain = Zeroizing::new(
            cipher(&key)
                .decrypt(
                    &Nonce::from(nonce),
                    Payload {
                        msg: &ciphertext,
                        aad: aad.as_bytes(),
                    },
                )
                .map_err(|_| VaultError::WrongPassword)?,
        );
        let contents: Contents =
            serde_json::from_slice(&plain).map_err(|e| VaultError::Corrupt(e.to_string()))?;
        Ok(Self {
            path,
            params,
            salt,
            key,
            credentials: contents
                .credentials
                .into_iter()
                .map(|c| (c.id.clone(), c))
                .collect(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lista sin secretos, ordenada por etiqueta.
    pub fn list(&self) -> Vec<CredentialMeta> {
        let mut out: Vec<_> = self
            .credentials
            .values()
            .map(CredentialMeta::from)
            .collect();
        out.sort_by_key(|c| c.label.to_lowercase());
        out
    }

    pub fn get(&self, id: &str) -> Option<&Credential> {
        self.credentials.get(id)
    }

    /// Añade una credencial y guarda. Devuelve su id.
    pub fn insert(&mut self, input: CredentialInput) -> Result<String> {
        let now = now();
        let id = loop {
            let id = hex(&random_bytes::<8>());
            if !self.credentials.contains_key(&id) {
                break id;
            }
        };
        self.credentials.insert(
            id.clone(),
            Credential {
                id: id.clone(),
                label: input.label,
                username: input.username,
                note: input.note,
                secret: input.secret,
                created_at: now,
                updated_at: now,
            },
        );
        self.save()?;
        Ok(id)
    }

    /// Reemplaza etiqueta, usuario, nota y secreto. Guarda.
    pub fn update(&mut self, id: &str, input: CredentialInput) -> Result<()> {
        let c = self
            .credentials
            .get_mut(id)
            .ok_or_else(|| VaultError::NoSuchCredential(id.into()))?;
        c.label = input.label;
        c.username = input.username;
        c.note = input.note;
        c.secret = input.secret;
        c.updated_at = now();
        self.save()
    }

    /// Cambia etiqueta y usuario sin tocar el secreto. Guarda.
    pub fn rename(&mut self, id: &str, label: String, username: Option<String>) -> Result<()> {
        let c = self
            .credentials
            .get_mut(id)
            .ok_or_else(|| VaultError::NoSuchCredential(id.into()))?;
        c.label = label;
        c.username = username;
        c.updated_at = now();
        self.save()
    }

    /// Pone o quita el certificado de una llave (caducan: se renuevan sin tocar la llave).
    pub fn set_certificate(&mut self, id: &str, value: Option<String>) -> Result<()> {
        let c = self
            .credentials
            .get_mut(id)
            .ok_or_else(|| VaultError::NoSuchCredential(id.into()))?;
        match &mut c.secret {
            Secret::PrivateKey { certificate, .. } => *certificate = value,
            Secret::Password { .. } => return Err(VaultError::NotAKey),
        }
        c.updated_at = now();
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.credentials
            .remove(id)
            .ok_or_else(|| VaultError::NoSuchCredential(id.into()))?;
        self.save()
    }

    /// Nueva sal y nueva clave; el contenido se vuelve a cifrar.
    pub fn change_master_password(&mut self, new_master: &str) -> Result<()> {
        if new_master.is_empty() {
            return Err(VaultError::EmptyPassword);
        }
        let salt = random_bytes::<SALT_LEN>();
        let key = derive_key(new_master, &salt, self.params)?;
        self.salt = salt;
        self.key = key;
        self.save()
    }

    /// Cifra con un nonce nuevo y escribe de forma atómica.
    pub fn save(&self) -> Result<()> {
        let contents = Contents {
            credentials: self.credentials.values().cloned().collect(),
        };
        let plain = Zeroizing::new(
            serde_json::to_vec(&contents).map_err(|e| VaultError::Corrupt(e.to_string()))?,
        );
        let nonce = random_bytes::<NONCE_LEN>();
        let aad = header_aad(self.params, &self.salt);
        let ciphertext = cipher(&self.key)
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &plain,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| VaultError::Corrupt("fallo al cifrar".into()))?;
        let file = VaultFile {
            format: FORMAT.into(),
            version: VERSION,
            kdf: KdfHeader {
                algorithm: "argon2id".into(),
                params: self.params,
                salt: B64.encode(self.salt),
            },
            cipher: CIPHER.into(),
            nonce: B64.encode(nonce),
            ciphertext: B64.encode(ciphertext),
        };
        let json =
            serde_json::to_vec_pretty(&file).map_err(|e| VaultError::Corrupt(e.to_string()))?;
        write_atomic(&self.path, &json)?;
        Ok(())
    }
}

pub(crate) fn derive_key(master: &str, salt: &[u8], p: KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(p.memory_kib, p.iterations, p.parallelism, Some(32))
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(master.as_bytes(), salt, key.as_mut())
        .map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(key)
}

pub(crate) fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(&(*key).into())
}

/// Cabecera autenticada: cambiar sal, coste o versión invalida el archivo.
fn header_aad(p: KdfParams, salt: &[u8]) -> String {
    format!(
        "{FORMAT}/{VERSION}/argon2id/{}/{}/{}/{}/{CIPHER}",
        p.memory_kib,
        p.iterations,
        p.parallelism,
        B64.encode(salt)
    )
}

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("el sistema no ofrece aleatoriedad");
    b
}

pub(crate) fn decode_fixed<const N: usize>(s: &str) -> Result<[u8; N]> {
    B64.decode(s)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| VaultError::Corrupt("campo base64 con longitud incorrecta".into()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

mod portable;
pub use portable::{
    DecryptedExport, ExportHeader, ImportReport, PortableSnapshot, decrypt_export, export_header,
};

#[cfg(test)]
mod tests;
