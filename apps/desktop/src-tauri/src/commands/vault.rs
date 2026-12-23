//! Comandos de la bóveda. La UI nunca recibe un secreto: solo metadatos.
//! Argon2id (lento a propósito) corre en `spawn_blocking`.

use serde::{Deserialize, Serialize};
use tauri::State;
use termx_vault::{CredentialInput, CredentialMeta, KdfParams, Secret, Vault};

use super::{blocking, error::CmdError};
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub exists: bool,
    pub unlocked: bool,
    pub path: String,
}

fn with_vault<T>(
    state: &AppState,
    f: impl FnOnce(&mut Vault) -> Result<T, CmdError>,
) -> Result<T, CmdError> {
    let mut guard = state
        .vault
        .lock()
        .map_err(|_| CmdError::internal("lock de bóveda envenenado"))?;
    let vault = guard.as_mut().ok_or_else(CmdError::vault_locked)?;
    f(vault)
}

#[tauri::command]
pub fn vault_status(state: State<'_, AppState>) -> VaultStatus {
    let path = state.paths.vault();
    VaultStatus {
        exists: Vault::exists(&path),
        unlocked: state.vault.lock().map(|v| v.is_some()).unwrap_or(false),
        path: path.display().to_string(),
    }
}

#[tauri::command]
pub async fn vault_create(state: State<'_, AppState>, master: String) -> Result<(), CmdError> {
    if master.chars().count() < 8 {
        return Err(CmdError::new(
            "shortMaster",
            "la contraseña maestra debe tener al menos 8 caracteres",
        ));
    }
    let path = state.paths.vault();
    let vault = blocking(move || Vault::create(path, &master, KdfParams::default())).await??;
    *state.vault.lock().map_err(|_| CmdError::internal("lock"))? = Some(vault);
    Ok(())
}

#[tauri::command]
pub async fn vault_unlock(state: State<'_, AppState>, master: String) -> Result<(), CmdError> {
    let path = state.paths.vault();
    let vault = blocking(move || Vault::open(path, &master)).await??;
    *state.vault.lock().map_err(|_| CmdError::internal("lock"))? = Some(vault);
    Ok(())
}

/// Suelta la bóveda: la clave derivada y los secretos se borran de memoria.
#[tauri::command]
pub fn vault_lock(state: State<'_, AppState>) {
    if let Ok(mut v) = state.vault.lock() {
        *v = None;
    }
}

#[tauri::command]
pub fn vault_list(state: State<'_, AppState>) -> Result<Vec<CredentialMeta>, CmdError> {
    with_vault(&state, |v| Ok(v.list()))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewSecret {
    Password {
        password: String,
    },
    /// Llave pegada (`pem`) o leída de un archivo (`path`).
    #[serde(rename_all = "camelCase")]
    PrivateKey {
        pem: Option<String>,
        path: Option<String>,
        passphrase: Option<String>,
        /// Certificado OpenSSH pegado. Con `path`, si falta, se usa `<path>-cert.pub`.
        certificate: Option<String>,
    },
    /// Genera una llave Ed25519 nueva dentro de la bóveda.
    GenerateEd25519,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCredential {
    pub label: String,
    pub username: Option<String>,
    pub secret: NewSecret,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCredential {
    pub id: String,
    /// Línea `authorized_keys` si es una llave (para copiarla al equipo).
    pub public_key: Option<String>,
}

/// Valida la llave (passphrase incluida) antes de guardarla.
fn build_input(req: NewCredential) -> Result<(CredentialInput, Option<String>), CmdError> {
    let label = req.label.trim().to_string();
    if label.is_empty() {
        return Err(CmdError::new(
            "emptyLabel",
            "la etiqueta no puede estar vacía",
        ));
    }
    let username = req
        .username
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());
    let (secret, note, public) = match req.secret {
        NewSecret::Password { password } => (Secret::password(password), None, None),
        NewSecret::PrivateKey {
            pem,
            path,
            passphrase,
            certificate,
        } => {
            let certificate = certificate
                .filter(|c| !c.trim().is_empty())
                .or_else(|| sibling_certificate(path.as_deref()?));
            let pem = match (pem.filter(|p| !p.trim().is_empty()), path) {
                (Some(pem), _) => pem,
                (None, Some(path)) => std::fs::read_to_string(super::session::expand_home(&path))?,
                (None, None) => return Err(CmdError::new("invalid", "falta la llave")),
            };
            let passphrase = passphrase.filter(|p| !p.is_empty());
            let info = termx_ssh::inspect_private_key(&pem, passphrase.as_deref())?;
            if let Some(c) = &certificate {
                termx_ssh::inspect_certificate(c, &pem, passphrase.as_deref())?;
            }
            let note = format!("{} {}", info.algorithm, info.fingerprint);
            (
                Secret::private_key(pem, passphrase).with_certificate(certificate),
                Some(note),
                Some(info.public_openssh),
            )
        }
        NewSecret::GenerateEd25519 => {
            let (pem, info) = termx_ssh::generate_ed25519(&format!("termx:{label}"))?;
            let note = format!("{} {}", info.algorithm, info.fingerprint);
            (
                Secret::private_key(pem, None),
                Some(note),
                Some(info.public_openssh),
            )
        }
    };
    Ok((
        CredentialInput {
            label,
            username,
            note,
            secret,
        },
        public,
    ))
}

fn sibling_certificate(path: &str) -> Option<String> {
    let mut cert = super::session::expand_home(path).into_os_string();
    cert.push("-cert.pub");
    std::fs::read_to_string(cert).ok()
}

#[tauri::command]
pub async fn vault_add(
    state: State<'_, AppState>,
    credential: NewCredential,
) -> Result<SavedCredential, CmdError> {
    let (input, public_key) = blocking(move || build_input(credential)).await??;
    let id = with_vault(&state, |v| Ok(v.insert(input)?))?;
    Ok(SavedCredential { id, public_key })
}

#[tauri::command]
pub fn vault_rename(
    state: State<'_, AppState>,
    id: String,
    label: String,
    username: Option<String>,
) -> Result<(), CmdError> {
    let label = label.trim().to_string();
    if label.is_empty() {
        return Err(CmdError::new(
            "emptyLabel",
            "la etiqueta no puede estar vacía",
        ));
    }
    let username = username.filter(|u| !u.trim().is_empty());
    with_vault(&state, |v| Ok(v.rename(&id, label, username)?))
}

#[tauri::command]
pub fn vault_delete(state: State<'_, AppState>, id: String) -> Result<(), CmdError> {
    with_vault(&state, |v| Ok(v.remove(&id)?))
}

/// Línea pública de una llave guardada, para copiarla a `authorized_keys`.
#[tauri::command]
pub fn vault_public_key(state: State<'_, AppState>, id: String) -> Result<String, CmdError> {
    with_vault(&state, |v| {
        let c = v
            .get(&id)
            .ok_or_else(|| CmdError::new("credentialMissing", "credencial no encontrada"))?;
        match &c.secret {
            Secret::PrivateKey {
                pem, passphrase, ..
            } => Ok(
                termx_ssh::inspect_private_key(pem, passphrase.as_ref().map(|p| p.as_str()))?
                    .public_openssh,
            ),
            Secret::Password { .. } => Err(CmdError::new("invalid", "no es una llave")),
        }
    })
}

/// Pone, renueva o quita (`None`) el certificado de una llave guardada.
#[tauri::command]
pub fn vault_set_certificate(
    state: State<'_, AppState>,
    id: String,
    certificate: Option<String>,
) -> Result<(), CmdError> {
    let certificate = certificate
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    with_vault(&state, |v| {
        if let Some(text) = &certificate {
            match v.get(&id).map(|c| &c.secret) {
                Some(Secret::PrivateKey {
                    pem, passphrase, ..
                }) => {
                    let passphrase = passphrase.as_ref().map(|p| p.as_str());
                    termx_ssh::inspect_certificate(text, pem, passphrase)?;
                }
                _ => return Err(CmdError::new("credentialMissing", "llave no encontrada")),
            }
        }
        Ok(v.set_certificate(&id, certificate)?)
    })
}

#[tauri::command]
pub async fn vault_change_master(
    state: State<'_, AppState>,
    current: String,
    new: String,
) -> Result<(), CmdError> {
    if new.chars().count() < 8 {
        return Err(CmdError::new(
            "shortMaster",
            "la contraseña maestra debe tener al menos 8 caracteres",
        ));
    }
    // Comprobar la actual abriendo de nuevo el archivo (no basta con estar desbloqueada).
    let path = state.paths.vault();
    let mut vault = blocking(move || Vault::open(path, &current)).await??;
    let vault = blocking(move || vault.change_master_password(&new).map(|_| vault)).await??;
    *state.vault.lock().map_err(|_| CmdError::internal("lock"))? = Some(vault);
    Ok(())
}

/// Exporta todas las credenciales a un archivo portable cifrado con `passphrase`
/// (puede ser distinta de la maestra). La bóveda debe estar abierta.
#[tauri::command]
pub async fn vault_export(
    state: State<'_, AppState>,
    path: String,
    passphrase: String,
) -> Result<usize, CmdError> {
    if passphrase.chars().count() < 8 {
        return Err(CmdError::new(
            "shortMaster",
            "la contraseña de la exportación debe tener al menos 8 caracteres",
        ));
    }
    // Se clona la bóveda abierta para no retener el lock mientras corre Argon2id.
    let (snapshot, count) = {
        let guard = state.vault.lock().map_err(|_| CmdError::internal("lock"))?;
        let vault = guard.as_ref().ok_or_else(CmdError::vault_locked)?;
        let count = vault.list().len();
        let snapshot = vault.portable_snapshot();
        (snapshot, count)
    };
    blocking(move || -> Result<(), CmdError> {
        let bytes = snapshot.export(&passphrase, KdfParams::default())?;
        std::fs::write(&path, bytes)?;
        Ok(())
    })
    .await??;
    Ok(count)
}

/// Fecha y número de credenciales de un archivo exportado (sin descifrarlo).
#[tauri::command]
pub fn vault_import_inspect(path: String) -> Result<termx_vault::ExportHeader, CmdError> {
    let data = read_export(&path)?;
    Ok(termx_vault::export_header(&data)?)
}

/// Descifra un archivo exportado y fusiona sus credenciales en la bóveda abierta.
#[tauri::command]
pub async fn vault_import(
    state: State<'_, AppState>,
    path: String,
    passphrase: String,
) -> Result<termx_vault::ImportReport, CmdError> {
    let data = read_export(&path)?;
    let decrypted = blocking(move || termx_vault::decrypt_export(&data, &passphrase)).await??;
    with_vault(&state, |v| Ok(v.merge_export(decrypted)?))
}

fn read_export(path: &str) -> Result<Vec<u8>, CmdError> {
    if std::fs::metadata(path)?.len() > 64 * 1024 * 1024 {
        return Err(termx_vault::VaultError::NotAnExport.into());
    }
    Ok(std::fs::read(path)?)
}
