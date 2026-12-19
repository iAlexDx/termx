//! Motor de IA **integrado**: TermX trae `llama-server` (llama.cpp, licencia MIT) dentro
//! del instalador y descarga el modelo cuando el usuario enciende la IA por primera vez.
//! Así no hay que instalar Ollama ni LM Studio aparte.
//!
//! * [`catalog`]: modelos descargables (licencias comerciales, SHA-256 fijado).
//! * [`download`]: descarga con progreso, reanudación y verificación.
//! * [`server`]: arranque y parada del proceso local.

pub mod catalog;
pub mod download;
pub mod server;

pub use catalog::{CATALOG, CatalogModel};
pub use download::{CancelFlag, DownloadSpec};
pub use server::{EngineConfig, ManagedEngine, find_server, reap_stale};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("esta instalación no incluye el motor de IA integrado")]
    NoServer,
    #[error("el modelo no está descargado")]
    NoModel,
    #[error("no se pudo iniciar el motor: {0}")]
    Spawn(std::io::Error),
    #[error("el motor se cerró al arrancar (código {code:?}): {log}")]
    Exited { code: Option<i32>, log: String },
    #[error("el motor no respondió a tiempo: {log}")]
    Timeout { log: String },
    #[error("descarga cancelada")]
    Cancelled,
    #[error("el archivo descargado no coincide con la suma SHA-256 esperada")]
    Corrupt,
    #[error("error de red: {0}")]
    Http(#[from] reqwest::Error),
    #[error("error de disco: {0}")]
    Io(#[from] std::io::Error),
}

/// Modelos `.gguf` presentes en `dir`, ordenados por nombre.
pub fn installed_models(dir: &std::path::Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let meta = e.metadata().ok()?;
            (meta.is_file() && name.to_ascii_lowercase().ends_with(".gguf"))
                .then_some((name, meta.len()))
        })
        .collect();
    out.sort();
    out
}

/// Nombre de archivo de modelo aceptable (sin rutas ni trucos).
pub fn valid_model_file(name: &str) -> bool {
    !name.is_empty()
        && name.to_ascii_lowercase().ends_with(".gguf")
        && !name.contains(['/', '\\', ':'])
        && !name.starts_with('.')
}
