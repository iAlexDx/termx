//! Actualizaciones automáticas (tauri-plugin-updater). El paquete viene firmado con la llave
//! del actualizador (minisign): sin firma válida no se instala nada.
//!
//! * Llave pública y dirección: fijadas al compilar (`TERMX_UPDATER_PUBKEY`,
//!   `TERMX_UPDATER_ENDPOINT`). Sin llave, la compilación no tiene actualizaciones automáticas
//!   (desarrollo) y la UI lo dice.
//! * En compilaciones de depuración, las mismas variables en tiempo de ejecución las sustituyen
//!   (pruebas E2E con un servidor local).
//! * «Buscar al iniciar» (la UI lo hace al arrancar) se puede apagar: entonces TermX no se
//!   conecta a nada por su cuenta.
//! * Antes de instalar, la UI avisa si la licencia no cubre la versión nueva (actualizaciones
//!   hasta: misma regla que `License::covers_release`, con la fecha de `latest.json`).

use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use super::error::CmdError;
use crate::state::AppState;

const DEFAULT_ENDPOINT: &str =
    "https://github.com/iAlexDx/termx/releases/latest/download/latest.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    #[serde(default = "yes")]
    pub check_on_start: bool,
}

fn yes() -> bool {
    true
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check_on_start: true,
        }
    }
}

impl UpdateSettings {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
}

/// Actualización encontrada y aún no instalada.
#[derive(Default)]
pub struct Pending(Mutex<Option<Update>>);

fn setting(name: &str, built: Option<&'static str>) -> Option<String> {
    if cfg!(debug_assertions)
        && let Ok(v) = std::env::var(name)
        && !v.trim().is_empty()
    {
        return Some(v);
    }
    built.map(str::to_string).filter(|s| !s.trim().is_empty())
}

fn pubkey() -> Option<String> {
    setting("TERMX_UPDATER_PUBKEY", option_env!("TERMX_UPDATER_PUBKEY"))
}

fn endpoint() -> String {
    setting(
        "TERMX_UPDATER_ENDPOINT",
        option_env!("TERMX_UPDATER_ENDPOINT"),
    )
    .unwrap_or_else(|| DEFAULT_ENDPOINT.into())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// Esta compilación tiene llave del actualizador y su edición incluye actualizaciones.
    pub configured: bool,
    /// La edición (p. ej. Lite portable) no tiene actualizaciones automáticas.
    pub not_in_edition: bool,
    pub current_version: String,
    pub check_on_start: bool,
    pub endpoint: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    /// Segundos Unix de la publicación, si el servidor la da.
    pub date: Option<u64>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum InstallEvent {
    Progress { downloaded: u64, total: Option<u64> },
    Installing,
}

fn not_configured() -> CmdError {
    CmdError::new(
        "updaterNotConfigured",
        "esta compilación no tiene actualizaciones automáticas",
    )
}

fn updater_err(e: tauri_plugin_updater::Error) -> CmdError {
    CmdError::new("updater", e.to_string())
}

#[tauri::command]
pub fn update_status(app: AppHandle, state: State<'_, AppState>) -> UpdateStatus {
    UpdateStatus {
        configured: pubkey().is_some() && crate::edition::has(crate::edition::Capability::Updater),
        not_in_edition: !crate::edition::has(crate::edition::Capability::Updater),
        current_version: app.package_info().version.to_string(),
        check_on_start: state
            .updates
            .lock()
            .map(|s| s.check_on_start)
            .unwrap_or(true),
        endpoint: endpoint(),
    }
}

#[tauri::command]
pub fn update_set_auto(state: State<'_, AppState>, check_on_start: bool) -> Result<(), CmdError> {
    let settings = UpdateSettings { check_on_start };
    std::fs::write(
        state.paths.updates(),
        serde_json::to_vec_pretty(&settings).map_err(|e| CmdError::internal(e.to_string()))?,
    )?;
    *state
        .updates
        .lock()
        .map_err(|_| CmdError::internal("lock"))? = settings;
    Ok(())
}

/// Consulta el servidor. `None` = ya es la última versión.
#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    pending: State<'_, Pending>,
) -> Result<Option<UpdateInfo>, CmdError> {
    crate::edition::require(crate::edition::Capability::Updater)?;
    let key = pubkey().ok_or_else(not_configured)?;
    let url = endpoint()
        .parse()
        .map_err(|_| CmdError::new("updater", "dirección de actualizaciones inválida"))?;
    let mut builder = app
        .updater_builder()
        .pubkey(key)
        .endpoints(vec![url])
        .map_err(updater_err)?;
    // Solo en depuración (servidor local de las pruebas); las publicaciones exigen HTTPS.
    if cfg!(debug_assertions) && endpoint().starts_with("http://127.0.0.1") {
        builder = builder.no_proxy();
    }
    let update = builder
        .build()
        .map_err(updater_err)?
        .check()
        .await
        .map_err(updater_err)?;
    let Some(update) = update else {
        *pending.0.lock().map_err(|_| CmdError::internal("lock"))? = None;
        return Ok(None);
    };
    let date = update
        .date
        .map(|d| u64::try_from(d.unix_timestamp()).unwrap_or(0));
    let info = UpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        date,
        notes: update.body.clone(),
    };
    *pending.0.lock().map_err(|_| CmdError::internal("lock"))? = Some(update);
    Ok(Some(info))
}

/// Descarga, comprueba la firma e instala la actualización encontrada por `update_check`.
#[tauri::command]
pub async fn update_install(
    pending: State<'_, Pending>,
    on_event: Channel<InstallEvent>,
) -> Result<(), CmdError> {
    let update = pending
        .0
        .lock()
        .map_err(|_| CmdError::internal("lock"))?
        .take()
        .ok_or_else(|| CmdError::new("updater", "no hay ninguna actualización pendiente"))?;
    crate::edition::require(crate::edition::Capability::Updater)?;
    let mut downloaded = 0u64;
    let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let progress = on_event.clone();
    update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                // Como mucho ~10 avisos por segundo.
                if last.elapsed().as_millis() >= 100 {
                    last = std::time::Instant::now();
                    let _ = progress.send(InstallEvent::Progress { downloaded, total });
                }
            },
            move || {
                let _ = on_event.send(InstallEvent::Installing);
            },
        )
        .await
        .map_err(updater_err)
}

/// Reinicia TermX (tras instalar una actualización).
#[tauri::command]
pub fn app_relaunch(app: AppHandle) {
    app.restart();
}
