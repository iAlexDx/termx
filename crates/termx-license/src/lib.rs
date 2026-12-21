//! # termx-license
//!
//! Licencias comerciales de TermX, verificadas **sin conexión**.
//!
//! ```text
//! TERMX1.<base64url(JSON de la licencia)>.<base64url(firma Ed25519)>
//! firma = Ed25519(llave privada del emisor, "TERMX1." + base64url(JSON))
//! ```
//!
//! * La app solo lleva las **llaves públicas** (fijadas al compilar, ver `build.rs`). Una
//!   licencia alterada, o firmada con otra llave, no verifica.
//! * Si la licencia caduca, la app sigue funcionando en **Free**: nunca se bloquea el acceso a
//!   las sesiones ni a la bóveda.
//! * «Actualizaciones hasta»: la licencia cubre las versiones publicadas hasta esa fecha. Una
//!   versión posterior funciona en Free con esa licencia, y el actualizador avisa antes de
//!   instalarla.
//! * Sin servidor de activación ni telemetría. Al ser offline, cambiar el reloj del equipo
//!   puede alargar una licencia con caducidad; los niveles por suscripción lo asumen.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

mod date;
pub use date::{format_date, parse_date};

#[cfg(feature = "issuer")]
pub mod issuer;

/// Prefijo y versión del formato.
pub const PREFIX: &str = "TERMX1";

const DAY: u64 = 86_400;

/// Llave pública de DESARROLLO. Su privada está en [`issuer::DEV_SEED`]: las licencias que
/// firma solo valen en compilaciones sin `TERMX_LICENSE_PUBKEYS`.
pub const DEV_PUBLIC_KEY: &str = "SoYTeY4Op8k0vTY66akM1r5Po6AqcP8yXnwUibT18u0=";

/// Nivel comercial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Free,
    Pro,
    Enterprise,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Free => "free",
            Tier::Pro => "pro",
            Tier::Enterprise => "enterprise",
        }
    }
}

impl std::str::FromStr for Tier {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "free" => Ok(Tier::Free),
            "pro" => Ok(Tier::Pro),
            "enterprise" => Ok(Tier::Enterprise),
            other => Err(format!("nivel desconocido: {other}")),
        }
    }
}

/// Funciones que dependen del nivel. Lo que no aparece aquí (SSH, Telnet, serie, SFTP,
/// pestañas, bóveda local y su exportación, fingerprinting, resaltado, snippets, túneles) es Free,
/// con los topes de [`Limits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Feature {
    /// Comando o teclado espejo a varias sesiones.
    MultiExec,
    /// Scripts Lua y Python contra una sesión.
    Scripting,
    /// IA local: explicar el último error de la consola. Free (no en Lite sin licencia).
    AiExplain,
    /// Copiloto de IA local completo (pedir comandos en lenguaje natural).
    AiCopilot,
    /// Túneles sin tope (Free tiene [`Limits::tunnels`]).
    UnlimitedTunnels,
    /// Previstas (V2): se listan para que la UI las muestre.
    /// Sincronizar la bóveda entre equipos con un archivo cifrado en una carpeta propia.
    VaultSync,
    TeamVaults,
    Sso,
    SessionAudit,
    /// Políticas centralizadas (apagar la IA, forzar ajustes).
    Policies,
}

impl Feature {
    pub const ALL: [Feature; 10] = [
        Feature::AiExplain,
        Feature::MultiExec,
        Feature::Scripting,
        Feature::AiCopilot,
        Feature::UnlimitedTunnels,
        Feature::VaultSync,
        Feature::TeamVaults,
        Feature::Sso,
        Feature::SessionAudit,
        Feature::Policies,
    ];

    /// Nivel mínimo que la incluye.
    pub fn min_tier(self) -> Tier {
        match self {
            Feature::AiExplain => Tier::Free,
            Feature::MultiExec
            | Feature::Scripting
            | Feature::AiCopilot
            | Feature::UnlimitedTunnels
            | Feature::VaultSync => Tier::Pro,
            Feature::TeamVaults | Feature::Sso | Feature::SessionAudit | Feature::Policies => {
                Tier::Enterprise
            }
        }
    }
}

/// Topes de uso sin licencia de pago. `None` = sin tope.
///
/// Free (instalable): hasta [`FREE_TUNNELS`] túneles abiertos a la vez. Lite (portable) sin
/// licencia: hasta [`LITE_PROFILES`] sesiones guardadas y [`LITE_SNIPPETS`] snippets, sin túneles
/// ni IA. Una licencia Pro o Enterprise quita todos los topes, también en Lite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    /// Sesiones guardadas (las carpetas no cuentan).
    pub profiles: Option<u32>,
    pub snippets: Option<u32>,
    /// Túneles L/R/D abiertos a la vez, sumando todas las sesiones.
    pub tunnels: Option<u32>,
    /// IA local (explicar error y copiloto).
    pub ai: bool,
}

pub const FREE_TUNNELS: u32 = 3;
pub const LITE_PROFILES: u32 = 25;
pub const LITE_SNIPPETS: u32 = 10;

impl Limits {
    pub const NONE: Limits = Limits {
        profiles: None,
        snippets: None,
        tunnels: None,
        ai: true,
    };

    /// Topes para un nivel en la edición instalable (`lite = false`) o en Lite portable.
    pub fn for_tier(tier: Tier, lite: bool) -> Self {
        match (tier, lite) {
            (Tier::Pro | Tier::Enterprise, _) => Self::NONE,
            (Tier::Free, false) => Limits {
                tunnels: Some(FREE_TUNNELS),
                ..Self::NONE
            },
            (Tier::Free, true) => Limits {
                profiles: Some(LITE_PROFILES),
                snippets: Some(LITE_SNIPPETS),
                tunnels: Some(0),
                ai: false,
            },
        }
    }
}

/// Contenido firmado de una licencia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseData {
    /// Versión del contenido (1).
    pub v: u32,
    /// Identificador para soporte (`TX-2026-000123`).
    pub id: String,
    /// A quién se emitió (persona u organización).
    pub licensee: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub tier: Tier,
    /// Puestos contratados (informativo: sin servidor no se cuentan instalaciones).
    pub seats: u32,
    /// Segundos Unix.
    pub issued: u64,
    /// Último día de validez (segundos Unix del inicio del día, UTC; vale hasta el final). `None` = perpetua.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
    /// Cubre las versiones publicadas hasta esta fecha. `None` = todas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates_until: Option<u64>,
    /// Funciones añadidas por encima del nivel (complementos).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<Feature>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LicenseError {
    #[error("no parece una licencia de TermX")]
    Malformed,
    #[error("versión de licencia no soportada: {0}")]
    Unsupported(String),
    #[error("la firma no es válida (licencia alterada o de otro emisor)")]
    BadSignature,
    #[error("llave pública inválida: {0}")]
    BadKey(String),
}

/// Licencia con firma comprobada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct License {
    pub data: LicenseData,
    /// Texto original, para guardarlo tal cual.
    pub raw: String,
}

/// Verificador con las llaves públicas aceptadas (varias, para poder rotarlas).
#[derive(Debug, Clone)]
pub struct Verifier {
    keys: Vec<VerifyingKey>,
    dev: bool,
}

impl Verifier {
    /// Llaves fijadas al compilar (`TERMX_LICENSE_PUBKEYS`) o, sin ellas, la de desarrollo.
    pub fn embedded() -> Self {
        match option_env!("TERMX_LICENSE_PUBKEYS").filter(|s| !s.trim().is_empty()) {
            Some(list) => {
                let keys = list.split(',').map(str::trim).filter(|s| !s.is_empty());
                Self::from_base64(keys).expect("TERMX_LICENSE_PUBKEYS inválida")
            }
            None => {
                let mut v = Self::from_base64([DEV_PUBLIC_KEY]).expect("llave de desarrollo");
                v.dev = true;
                v
            }
        }
    }

    pub fn from_base64<'a>(keys: impl IntoIterator<Item = &'a str>) -> Result<Self, LicenseError> {
        let keys = keys
            .into_iter()
            .map(|k| {
                let bytes: [u8; 32] = STANDARD
                    .decode(k)
                    .ok()
                    .and_then(|b| b.try_into().ok())
                    .ok_or_else(|| LicenseError::BadKey(k.into()))?;
                VerifyingKey::from_bytes(&bytes).map_err(|e| LicenseError::BadKey(e.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if keys.is_empty() {
            return Err(LicenseError::BadKey("ninguna".into()));
        }
        Ok(Self { keys, dev: false })
    }

    /// `true` si solo acepta la llave de desarrollo.
    pub fn is_dev(&self) -> bool {
        self.dev
    }

    /// Comprueba formato y firma. No mira fechas: eso es [`License::status`].
    pub fn verify(&self, text: &str) -> Result<License, LicenseError> {
        let raw: String = text.split_whitespace().collect();
        let mut parts = raw.split('.');
        let (Some(prefix), Some(body), Some(sig), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(LicenseError::Malformed);
        };
        if prefix != PREFIX {
            return Err(if prefix.starts_with("TERMX") {
                LicenseError::Unsupported(prefix.into())
            } else {
                LicenseError::Malformed
            });
        }
        let sig: [u8; 64] = B64
            .decode(sig)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or(LicenseError::Malformed)?;
        let sig = Signature::from_bytes(&sig);
        let signed = signed_bytes(body);
        if !self
            .keys
            .iter()
            .any(|k| k.verify_strict(&signed, &sig).is_ok())
        {
            return Err(LicenseError::BadSignature);
        }
        let json = B64.decode(body).map_err(|_| LicenseError::Malformed)?;
        let data: LicenseData =
            serde_json::from_slice(&json).map_err(|_| LicenseError::Malformed)?;
        if data.v != 1 {
            return Err(LicenseError::Unsupported(format!("v{}", data.v)));
        }
        Ok(License {
            data,
            raw: raw.clone(),
        })
    }
}

fn signed_bytes(body: &str) -> Vec<u8> {
    format!("{PREFIX}.{body}").into_bytes()
}

/// Estado de una licencia en este momento y en esta versión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Valid,
    Expired,
    /// Esta versión se publicó después de «actualizaciones hasta».
    NotCovered,
}

impl License {
    pub fn status(&self, now: u64, build_date: u64) -> Status {
        if self
            .data
            .expires
            .is_some_and(|e| now >= e.saturating_add(DAY))
        {
            Status::Expired
        } else if build_date > 0 && !self.covers_release(build_date) {
            Status::NotCovered
        } else {
            Status::Valid
        }
    }

    /// ¿Cubre una versión publicada en `release_date`? (Para avisar antes de actualizar.)
    pub fn covers_release(&self, release_date: u64) -> bool {
        self.data
            .updates_until
            .is_none_or(|u| release_date < u.saturating_add(DAY))
    }
}

/// Fecha de esta compilación (`TERMX_BUILD_DATE`); 0 en desarrollo.
pub fn build_date() -> u64 {
    option_env!("TERMX_BUILD_DATE")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Lo que la app puede hacer ahora: la licencia instalada (si verifica) y su estado.
#[derive(Debug, Clone)]
pub struct Gate {
    license: Option<License>,
    status: Option<Status>,
}

impl Gate {
    pub fn free() -> Self {
        Self {
            license: None,
            status: None,
        }
    }

    pub fn new(license: Option<License>, now: u64, build_date: u64) -> Self {
        let status = license.as_ref().map(|l| l.status(now, build_date));
        Self { license, status }
    }

    /// Nivel efectivo: el de la licencia si está vigente; si no, Free.
    pub fn tier(&self) -> Tier {
        match (&self.license, self.status) {
            (Some(l), Some(Status::Valid)) => l.data.tier,
            _ => Tier::Free,
        }
    }

    pub fn allows(&self, f: Feature) -> bool {
        self.tier() >= f.min_tier()
            || (self.status == Some(Status::Valid)
                && self
                    .license
                    .as_ref()
                    .is_some_and(|l| l.data.features.contains(&f)))
    }

    pub fn license(&self) -> Option<&License> {
        self.license.as_ref()
    }

    pub fn status(&self) -> Option<Status> {
        self.status
    }

    /// Topes de uso ahora; los complementos de la licencia (`UnlimitedTunnels`) también los quitan.
    pub fn limits(&self, lite: bool) -> Limits {
        let mut l = Limits::for_tier(self.tier(), lite);
        if self.allows(Feature::UnlimitedTunnels) {
            l.tunnels = None;
        }
        l
    }

    /// Funciones habilitadas ahora.
    pub fn features(&self) -> Vec<Feature> {
        Feature::ALL
            .into_iter()
            .filter(|f| self.allows(*f))
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    License(#[from] LicenseError),
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
}

/// Lee la licencia guardada (`license.key`, el texto tal cual). Ausente = `Ok(None)`.
pub fn load(path: &Path, verifier: &Verifier) -> Result<Option<License>, StoreError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(verifier.verify(&text)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Guarda el texto de la licencia (escritura atómica).
pub fn save(path: &Path, license: &License) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, format!("{}\n", license.raw))?;
    std::fs::rename(tmp, path)
}

/// Firma con una semilla Ed25519 arbitraria. Solo pruebas y herramienta de emisión.
#[cfg(any(test, feature = "issuer"))]
pub(crate) fn sign_with(seed: &[u8; 32], data: &LicenseData) -> String {
    use ed25519_dalek::{Signer, SigningKey};
    let body = B64.encode(serde_json::to_vec(data).expect("JSON de licencia"));
    let sig = SigningKey::from_bytes(seed).sign(&signed_bytes(&body));
    format!("{PREFIX}.{body}.{}", B64.encode(sig.to_bytes()))
}

/// Semilla aleatoria para una llave nueva y su llave pública en base64.
pub fn generate_keypair() -> ([u8; 32], String) {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).expect("el sistema no ofrece aleatoriedad");
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key();
    (seed, STANDARD.encode(public.to_bytes()))
}

/// Llave pública (base64) de una semilla.
pub fn public_key_of(seed: &[u8; 32]) -> String {
    STANDARD.encode(
        ed25519_dalek::SigningKey::from_bytes(seed)
            .verifying_key()
            .to_bytes(),
    )
}

#[cfg(test)]
mod tests;
