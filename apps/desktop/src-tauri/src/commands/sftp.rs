//! Panel SFTP: navega y transfiere por la conexión SSH de la pestaña activa.
//! Las transferencias corren en segundo plano; la UI recibe el avance por un
//! `Channel` (como mucho ~10 mensajes por segundo) y puede cancelarlas.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use termx_sftp::{Listing, Progress, SftpClient};

use super::error::CmdError;
use super::session::{expand_home, session};
use super::tunnels::require_ssh;
use crate::state::{AppState, LiveSession, SessionId};

/// Cliente SFTP de la sesión; se abre la primera vez (un canal más en la conexión).
pub(super) async fn client(live: &LiveSession) -> Result<Arc<SftpClient>, CmdError> {
    crate::edition::require(crate::edition::Capability::Sftp)?;
    let mut slot = live.sftp.lock().await;
    if let Some(c) = slot.as_ref() {
        return Ok(c.clone());
    }
    let conn = require_ssh(live)?;
    let c = Arc::new(SftpClient::open(&conn).await?);
    *slot = Some(c.clone());
    Ok(c)
}

#[tauri::command]
pub async fn sftp_home(state: State<'_, AppState>, id: SessionId) -> Result<String, CmdError> {
    Ok(client(session(&state, id)?.as_ref()).await?.home().await?)
}

#[tauri::command]
pub async fn sftp_list(
    state: State<'_, AppState>,
    id: SessionId,
    path: String,
) -> Result<Listing, CmdError> {
    Ok(client(session(&state, id)?.as_ref())
        .await?
        .list(&path)
        .await?)
}

#[tauri::command]
pub async fn sftp_mkdir(
    state: State<'_, AppState>,
    id: SessionId,
    path: String,
) -> Result<(), CmdError> {
    Ok(client(session(&state, id)?.as_ref())
        .await?
        .mkdir(&path)
        .await?)
}

#[tauri::command]
pub async fn sftp_rename(
    state: State<'_, AppState>,
    id: SessionId,
    from: String,
    to: String,
) -> Result<(), CmdError> {
    Ok(client(session(&state, id)?.as_ref())
        .await?
        .rename(&from, &to)
        .await?)
}

#[tauri::command]
pub async fn sftp_remove(
    state: State<'_, AppState>,
    id: SessionId,
    path: String,
) -> Result<u32, CmdError> {
    Ok(client(session(&state, id)?.as_ref())
        .await?
        .remove(&path)
        .await?)
}

/// Mensajes de una transferencia.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TransferEvent {
    #[serde(rename_all = "camelCase")]
    Progress {
        transfer_id: u32,
        #[serde(flatten)]
        progress: Progress,
    },
    /// `path`: ruta creada (local en descargas, remota en subidas).
    #[serde(rename_all = "camelCase")]
    Done { transfer_id: u32, path: String },
    #[serde(rename_all = "camelCase")]
    Failed { transfer_id: u32, error: CmdError },
}

/// Limita los mensajes de avance a uno cada 100 ms (más el primero y el último).
struct Throttle {
    last: Option<Instant>,
}

impl Throttle {
    fn ready(&mut self, p: &Progress) -> bool {
        let now = Instant::now();
        let due = self
            .last
            .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(100));
        if due || p.done == p.total {
            self.last = Some(now);
            true
        } else {
            false
        }
    }
}

/// Carpeta de descargas por defecto del SO.
#[tauri::command]
pub fn default_download_dir(app: AppHandle) -> Result<String, CmdError> {
    app.path()
        .download_dir()
        .or_else(|_| app.path().home_dir())
        .map(|p| p.display().to_string())
        .map_err(|e| CmdError::internal(e.to_string()))
}

#[tauri::command]
pub async fn sftp_download(
    state: State<'_, AppState>,
    app: AppHandle,
    id: SessionId,
    remote: String,
    local_dir: String,
    on_progress: Channel<TransferEvent>,
) -> Result<u32, CmdError> {
    let sftp = client(session(&state, id)?.as_ref()).await?;
    let local_dir = expand_home(&local_dir);
    let (transfer_id, cancel) = state.new_transfer();
    tauri::async_runtime::spawn(async move {
        let mut throttle = Throttle { last: None };
        let result = sftp
            .download(&remote, &local_dir, &cancel, |p| {
                if throttle.ready(p) {
                    let _ = on_progress.send(TransferEvent::Progress {
                        transfer_id,
                        progress: p.clone(),
                    });
                }
            })
            .await;
        finish(
            &app,
            &on_progress,
            transfer_id,
            result.map(|p| p.display().to_string()),
        );
    });
    Ok(transfer_id)
}

#[tauri::command]
pub async fn sftp_upload(
    state: State<'_, AppState>,
    app: AppHandle,
    id: SessionId,
    paths: Vec<String>,
    remote_dir: String,
    on_progress: Channel<TransferEvent>,
) -> Result<u32, CmdError> {
    if paths.is_empty() {
        return Err(CmdError::new("invalid", "nada que subir"));
    }
    let sftp = client(session(&state, id)?.as_ref()).await?;
    let (transfer_id, cancel) = state.new_transfer();
    tauri::async_runtime::spawn(async move {
        let mut throttle = Throttle { last: None };
        let mut last = String::new();
        let mut result = Ok(String::new());
        for path in paths {
            let local = expand_home(&path);
            match sftp
                .upload(&local, &remote_dir, &cancel, |p| {
                    if throttle.ready(p) {
                        let _ = on_progress.send(TransferEvent::Progress {
                            transfer_id,
                            progress: p.clone(),
                        });
                    }
                })
                .await
            {
                Ok(remote) => last = remote,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        finish(&app, &on_progress, transfer_id, result.map(|_| last));
    });
    Ok(transfer_id)
}

fn finish(
    app: &AppHandle,
    channel: &Channel<TransferEvent>,
    transfer_id: u32,
    result: Result<String, termx_sftp::SftpError>,
) {
    app.state::<AppState>().end_transfer(transfer_id);
    let _ = channel.send(match result {
        Ok(path) => TransferEvent::Done { transfer_id, path },
        Err(e) => TransferEvent::Failed {
            transfer_id,
            error: e.into(),
        },
    });
}

#[tauri::command]
pub fn transfer_cancel(state: State<'_, AppState>, transfer_id: u32) {
    if let Some(flag) = state
        .transfers
        .lock()
        .ok()
        .and_then(|t| t.get(&transfer_id).cloned())
    {
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Carpeta de inicio del usuario (panel local de Transferencias).
#[tauri::command]
pub fn local_home(app: AppHandle) -> Result<String, CmdError> {
    app.path()
        .home_dir()
        .map(|p| p.display().to_string())
        .map_err(|e| CmdError::internal(e.to_string()))
}

/// Contenido de una carpeta del propio equipo, con el mismo formato que `sftp_list`.
#[tauri::command]
pub async fn local_list(path: String) -> Result<Listing, CmdError> {
    tokio::task::spawn_blocking(move || list_local(&expand_home(&path)))
        .await
        .map_err(|e| CmdError::internal(e.to_string()))?
}

fn list_local(dir: &std::path::Path) -> Result<Listing, CmdError> {
    use termx_sftp::{Entry, EntryKind};
    let io = |e: std::io::Error| CmdError::new("localIo", format!("{}: {e}", dir.display()));
    let dir = dir.canonicalize().map_err(io)?;
    let mut entries = Vec::new();
    for item in std::fs::read_dir(&dir).map_err(io)? {
        let Ok(item) = item else { continue };
        let Ok(meta) = item.metadata() else { continue };
        let kind = if meta.is_dir() {
            EntryKind::Dir
        } else if meta.is_file() {
            EntryKind::File
        } else if meta.file_type().is_symlink() {
            EntryKind::Link
        } else {
            EntryKind::Other
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            kind,
            size: if kind == EntryKind::Dir {
                0
            } else {
                meta.len()
            },
            modified,
            permissions: None,
        });
    }
    entries.sort_by(|a, b| {
        (b.kind == EntryKind::Dir)
            .cmp(&(a.kind == EntryKind::Dir))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    // Rutas de Windows sin el prefijo `\\?\` que pone canonicalize.
    let path = dir.display().to_string();
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path).to_string();
    Ok(Listing { path, entries })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_listing_puts_folders_first() {
        let dir = std::env::temp_dir().join(format!("termx-local-list-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("zeta")).unwrap();
        std::fs::write(dir.join("Alfa.txt"), b"hola").unwrap();
        std::fs::write(dir.join("beta.cfg"), b"x").unwrap();
        let l = list_local(&dir).unwrap();
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["zeta", "Alfa.txt", "beta.cfg"]);
        assert_eq!(l.entries[1].size, 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
