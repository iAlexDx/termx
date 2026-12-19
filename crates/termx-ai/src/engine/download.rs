//! Descarga de modelos con progreso, reanudación y verificación SHA-256.
//!
//! Es la **única** conexión de TermX fuera de este equipo relacionada con la IA, y solo
//! ocurre cuando el usuario pulsa «Descargar». No envía nada: es un GET del archivo.
//! Respeta el proxy del sistema (redes corporativas).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::EngineError;

/// Qué bajar y cómo comprobarlo.
#[derive(Debug, Clone)]
pub struct DownloadSpec {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// Cancelación cooperativa: el siguiente bloque recibido corta la descarga.
/// El archivo `.part` se conserva para reanudar.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Ruta del archivo a medio bajar.
pub fn partial_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Descarga `spec.url` en `dest`. Si existe `dest.part`, continúa donde se quedó (HTTP Range).
/// `progress(bajado, total)` se llama como mucho unas 10 veces por segundo.
/// Al terminar comprueba tamaño y SHA-256 y solo entonces renombra a `dest`.
pub async fn download(
    spec: &DownloadSpec,
    dest: &Path,
    cancel: &CancelFlag,
    mut progress: impl FnMut(u64, u64) + Send,
) -> Result<(), EngineError> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let part = partial_path(dest);
    let mut hasher = Sha256::new();
    let mut have = 0u64;

    // Lo ya bajado entra en la suma antes de seguir.
    if let Ok(mut f) = tokio::fs::File::open(&part).await {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            have += n as u64;
        }
    }
    if have > spec.size {
        // Más grande que el modelo: no es nuestro archivo.
        tokio::fs::remove_file(&part).await?;
        hasher = Sha256::new();
        have = 0;
    }

    let total = spec.size;
    if have < total {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .user_agent(concat!("TermX/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let mut req = http.get(&spec.url);
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut resp = req.send().await?.error_for_status()?;
        if have > 0 && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            // El servidor ignoró el Range: se empieza de cero.
            hasher = Sha256::new();
            have = 0;
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(&part)
            .await?;
        progress(have, total);
        let mut last = std::time::Instant::now();
        while let Some(chunk) = resp.chunk().await? {
            if cancel.is_cancelled() {
                file.flush().await?;
                return Err(EngineError::Cancelled);
            }
            have += chunk.len() as u64;
            if have > total {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err(EngineError::Corrupt);
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            if last.elapsed() >= Duration::from_millis(100) {
                progress(have, total);
                last = std::time::Instant::now();
            }
        }
        file.flush().await?;
        file.sync_all().await?;
    }
    progress(have, total);

    let digest = hex(&hasher.finalize());
    if have != total || !digest.eq_ignore_ascii_case(&spec.sha256) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(EngineError::Corrupt);
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

/// SHA-256 de un archivo (para tests y para verificar importaciones).
pub async fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}
