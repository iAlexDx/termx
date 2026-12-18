//! Exportación portable: las credenciales en un archivo cifrado con una contraseña propia,
//! para llevarlas a otro equipo o guardar una copia. Mismo esquema que la bóveda
//! (Argon2id + AES-256-GCM, cabecera autenticada), con otra sal, otro formato y la fecha.
//!
//! ```text
//! { format: "termx-vault-export", version, exported_at, count, kdf{…, salt}, cipher, nonce, ciphertext }
//! ```
//!
//! Importar **fusiona**: una credencial nueva se añade; si ya existe con el mismo id, gana la
//! modificada más tarde; si es idéntica, no se toca. Nunca se borra nada de la bóveda local.

use aes_gcm::Nonce;
use aes_gcm::aead::{Aead, Payload};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    CIPHER, Contents, Credential, KdfParams, NONCE_LEN, Result, SALT_LEN, Vault, VaultError,
    cipher, decode_fixed, derive_key, now, random_bytes,
};

const EXPORT_FORMAT: &str = "termx-vault-export";
const EXPORT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ExportKdf {
    algorithm: String,
    #[serde(flatten)]
    params: KdfParams,
    salt: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportFile {
    format: String,
    version: u32,
    exported_at: u64,
    /// Número de credenciales (en claro, para mostrarlo antes de pedir la contraseña).
    count: usize,
    kdf: ExportKdf,
    cipher: String,
    nonce: String,
    ciphertext: String,
}

/// Datos en claro de una exportación, para enseñarlos antes de pedir la contraseña.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportHeader {
    pub exported_at: u64,
    pub count: usize,
}

/// Resultado de una importación.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub added: usize,
    /// Ya existían y la del archivo era más reciente.
    pub updated: usize,
    /// Ya existían iguales o más recientes en local.
    pub unchanged: usize,
}

fn aad(f: &ExportFile) -> String {
    format!(
        "{EXPORT_FORMAT}/{EXPORT_VERSION}/{}/{}/argon2id/{}/{}/{}/{}/{CIPHER}",
        f.exported_at,
        f.count,
        f.kdf.params.memory_kib,
        f.kdf.params.iterations,
        f.kdf.params.parallelism,
        f.kdf.salt
    )
}

fn parse(data: &[u8]) -> Result<ExportFile> {
    let file: ExportFile = serde_json::from_slice(data).map_err(|_| VaultError::NotAnExport)?;
    if file.format != EXPORT_FORMAT {
        return Err(VaultError::NotAnExport);
    }
    if file.version != EXPORT_VERSION || file.kdf.algorithm != "argon2id" || file.cipher != CIPHER {
        return Err(VaultError::Unsupported(format!(
            "{} v{}",
            file.format, file.version
        )));
    }
    Ok(file)
}

/// Fecha y número de credenciales de un archivo exportado, sin descifrarlo.
pub fn export_header(data: &[u8]) -> Result<ExportHeader> {
    let f = parse(data)?;
    Ok(ExportHeader {
        exported_at: f.exported_at,
        count: f.count,
    })
}

/// Contenido comparable de una credencial (sin fechas).
fn same(a: &Credential, b: &Credential) -> bool {
    let key = |c: &Credential| {
        Zeroizing::new(
            serde_json::to_string(&(&c.label, &c.username, &c.note, &c.secret)).unwrap_or_default(),
        )
    };
    *key(a) == *key(b)
}

/// Copia de las credenciales para exportarlas sin retener la bóveda (Argon2id tarda).
pub struct PortableSnapshot {
    credentials: Vec<Credential>,
}

impl PortableSnapshot {
    /// Cifra las credenciales con `passphrase`. Llamar desde `spawn_blocking`.
    pub fn export(&self, passphrase: &str, params: KdfParams) -> Result<Vec<u8>> {
        if passphrase.is_empty() {
            return Err(VaultError::EmptyPassword);
        }
        let salt = random_bytes::<SALT_LEN>();
        let nonce = random_bytes::<NONCE_LEN>();
        let key = derive_key(passphrase, &salt, params)?;
        let contents = Contents {
            credentials: self.credentials.clone(),
        };
        let plain = Zeroizing::new(
            serde_json::to_vec(&contents).map_err(|e| VaultError::Corrupt(e.to_string()))?,
        );
        let mut file = ExportFile {
            format: EXPORT_FORMAT.into(),
            version: EXPORT_VERSION,
            exported_at: now(),
            count: contents.credentials.len(),
            kdf: ExportKdf {
                algorithm: "argon2id".into(),
                params,
                salt: B64.encode(salt),
            },
            cipher: CIPHER.into(),
            nonce: B64.encode(nonce),
            ciphertext: String::new(),
        };
        let aad = aad(&file);
        let ct = cipher(&key)
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &plain,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| VaultError::Corrupt("fallo al cifrar".into()))?;
        file.ciphertext = B64.encode(ct);
        serde_json::to_vec_pretty(&file).map_err(|e| VaultError::Corrupt(e.to_string()))
    }
}

/// Credenciales descifradas de un archivo exportado, listas para fusionar.
pub struct DecryptedExport {
    credentials: Vec<Credential>,
}

impl DecryptedExport {
    pub fn len(&self) -> usize {
        self.credentials.len()
    }
    pub fn is_empty(&self) -> bool {
        self.credentials.is_empty()
    }
}

/// Descifra un archivo exportado. Llamar desde `spawn_blocking`.
pub fn decrypt_export(data: &[u8], passphrase: &str) -> Result<DecryptedExport> {
    let file = parse(data)?;
    let salt: [u8; SALT_LEN] = decode_fixed(&file.kdf.salt)?;
    let nonce: [u8; NONCE_LEN] = decode_fixed(&file.nonce)?;
    let ct = B64
        .decode(&file.ciphertext)
        .map_err(|e| VaultError::Corrupt(e.to_string()))?;
    let key = derive_key(passphrase, &salt, file.kdf.params)?;
    let aad = aad(&file);
    let plain = Zeroizing::new(
        cipher(&key)
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: &ct,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| VaultError::WrongPassword)?,
    );
    let contents: Contents =
        serde_json::from_slice(&plain).map_err(|e| VaultError::Corrupt(e.to_string()))?;
    Ok(DecryptedExport {
        credentials: contents.credentials,
    })
}

impl Vault {
    pub fn portable_snapshot(&self) -> PortableSnapshot {
        PortableSnapshot {
            credentials: self.credentials.values().cloned().collect(),
        }
    }

    /// Exporta todo con `passphrase` (atajo de [`Vault::portable_snapshot`]).
    pub fn export_portable(&self, passphrase: &str, params: KdfParams) -> Result<Vec<u8>> {
        self.portable_snapshot().export(passphrase, params)
    }

    /// Descifra y fusiona (atajo de [`decrypt_export`] + [`Vault::merge_export`]).
    pub fn import_portable(&mut self, data: &[u8], passphrase: &str) -> Result<ImportReport> {
        let decrypted = decrypt_export(data, passphrase)?;
        self.merge_export(decrypted)
    }

    /// Fusiona credenciales importadas. Guarda si cambió algo.
    pub fn merge_export(&mut self, import: DecryptedExport) -> Result<ImportReport> {
        let mut report = ImportReport::default();
        for c in import.credentials {
            match self.credentials.get(&c.id) {
                None => {
                    report.added += 1;
                    self.credentials.insert(c.id.clone(), c);
                }
                Some(local) if !same(local, &c) && c.updated_at > local.updated_at => {
                    report.updated += 1;
                    self.credentials.insert(c.id.clone(), c);
                }
                Some(_) => report.unchanged += 1,
            }
        }
        if report.added + report.updated > 0 {
            self.save()?;
        }
        Ok(report)
    }
}
