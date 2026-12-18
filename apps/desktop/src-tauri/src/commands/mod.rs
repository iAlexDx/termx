pub mod error;
pub mod host_key;
pub mod known_hosts;
pub mod profiles;
pub mod session;
pub mod vault;

/// Trabajo de CPU o disco fuera del runtime async (regla 2 del documento de arquitectura).
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, error::CmdError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| error::CmdError::internal(e.to_string()))
}
