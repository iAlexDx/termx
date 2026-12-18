//! Licencia: estado, activar (pegar el texto o abrir el archivo) y quitar.
//! La verificación es local (Ed25519); no se contacta ningún servidor.

use serde::Serialize;
use tauri::State;
use termx_license::{Feature, Gate, License, LicenseError, Status, Tier};

use super::error::CmdError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureInfo {
    pub feature: Feature,
    pub min_tier: Tier,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseStatus {
    /// Nivel efectivo ahora.
    pub tier: Tier,
    /// `None` = sin licencia (Free).
    pub status: Option<Status>,
    pub id: Option<String>,
    pub licensee: Option<String>,
    pub email: Option<String>,
    pub licensed_tier: Option<Tier>,
    pub seats: Option<u32>,
    pub issued: Option<u64>,
    pub expires: Option<u64>,
    pub updates_until: Option<u64>,
    pub features: Vec<FeatureInfo>,
    /// Compilación de desarrollo: solo acepta licencias firmadas con la llave de pruebas.
    pub dev_build: bool,
    /// Fecha de esta versión (0 = desarrollo).
    pub build_date: u64,
    /// La licencia guardada no verificó (archivo dañado o de otro emisor).
    pub load_error: Option<String>,
}

pub fn status_of(state: &AppState) -> LicenseStatus {
    let lic = state.license.read().expect("lock de licencia");
    let gate = &lic.gate;
    let d = gate.license().map(|l| &l.data);
    LicenseStatus {
        tier: gate.tier(),
        status: gate.status(),
        id: d.map(|d| d.id.clone()),
        licensee: d.map(|d| d.licensee.clone()),
        email: d.and_then(|d| d.email.clone()),
        licensed_tier: d.map(|d| d.tier),
        seats: d.map(|d| d.seats),
        issued: d.map(|d| d.issued),
        expires: d.and_then(|d| d.expires),
        updates_until: d.and_then(|d| d.updates_until),
        features: Feature::ALL
            .into_iter()
            .map(|f| FeatureInfo {
                feature: f,
                min_tier: f.min_tier(),
                enabled: gate.allows(f),
            })
            .collect(),
        dev_build: lic.verifier.is_dev(),
        build_date: termx_license::build_date(),
        load_error: lic.load_error.clone(),
    }
}

impl From<LicenseError> for CmdError {
    fn from(e: LicenseError) -> Self {
        let code = match e {
            LicenseError::BadSignature => "licenseSignature",
            LicenseError::Unsupported(_) => "licenseUnsupported",
            _ => "licenseMalformed",
        };
        Self::new(code, e.to_string())
    }
}

#[tauri::command]
pub fn license_status(state: State<'_, AppState>) -> LicenseStatus {
    status_of(&state)
}

fn install(state: &AppState, license: License) -> Result<LicenseStatus, CmdError> {
    termx_license::save(&state.paths.license(), &license)?;
    {
        let mut lic = state.license.write().expect("lock de licencia");
        lic.gate = Gate::new(
            Some(license),
            termx_license::now(),
            termx_license::build_date(),
        );
        lic.load_error = None;
    }
    Ok(status_of(state))
}

/// Verifica el texto pegado y, si es válido, lo guarda y lo aplica al momento.
#[tauri::command]
pub fn license_activate(
    state: State<'_, AppState>,
    text: String,
) -> Result<LicenseStatus, CmdError> {
    let license = state
        .license
        .read()
        .expect("lock de licencia")
        .verifier
        .verify(&text)?;
    install(&state, license)
}

/// Igual que [`license_activate`] con el contenido de un archivo `.lic`.
#[tauri::command]
pub fn license_activate_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<LicenseStatus, CmdError> {
    let meta = std::fs::metadata(&path)?;
    if meta.len() > 64 * 1024 {
        return Err(LicenseError::Malformed.into());
    }
    let text = std::fs::read_to_string(&path)?;
    license_activate(state, text)
}

/// Quita la licencia: la app vuelve a Free (no se pierde nada).
#[tauri::command]
pub fn license_remove(state: State<'_, AppState>) -> Result<LicenseStatus, CmdError> {
    match std::fs::remove_file(state.paths.license()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    {
        let mut lic = state.license.write().expect("lock de licencia");
        lic.gate = Gate::free();
        lic.load_error = None;
    }
    Ok(status_of(&state))
}
