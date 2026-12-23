pub mod ai;
pub mod auth_prompt;
pub mod error;
pub mod highlight;
pub mod history;
pub mod host_key;
pub mod import;
pub mod known_hosts;
pub mod license;
pub mod logging;
pub mod multiexec;
pub mod profiles;
pub mod scripts;
pub mod serial;
pub mod session;
pub mod sftp;
pub mod snippets;
pub mod tunnels;
pub mod updates;
pub mod vault;

/// Trabajo de CPU o disco fuera del runtime async (regla 2 del documento de arquitectura).
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, error::CmdError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| error::CmdError::internal(e.to_string()))
}
