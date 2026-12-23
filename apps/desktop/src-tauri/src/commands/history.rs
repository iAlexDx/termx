//! Historial de comandos del autocompletado (crate `termx-history`). Se guarda en
//! `history.json`; nada de esto habla con el equipo salvo `history_remote`, que lee el
//! historial de la shell por SFTP y solo lo pide la UI en sesiones Linux.

use std::time::{SystemTime, UNIX_EPOCH};

use tauri::State;
use termx_history::{EntryView, HistoryStore, NewEntry, RemoteCommand};

use super::session::session;
use super::{blocking, error::CmdError};
use crate::state::{AppState, SessionId};

/// Lo último de cada archivo de historial remoto.
const REMOTE_TAIL: u64 = 256 * 1024;

fn poisoned<T>(_: T) -> CmdError {
    CmdError::internal("lock del historial envenenado")
}

async fn mutate<T>(
    state: &AppState,
    f: impl FnOnce(&mut HistoryStore) -> Option<T>,
) -> Result<Option<T>, CmdError> {
    let _save = state.history_save.lock().await;
    let (out, snapshot) = {
        let mut store = state.history.lock().map_err(poisoned)?;
        match f(&mut store) {
            Some(out) => (out, store.clone()),
            None => return Ok(None),
        }
    };
    let path = state.paths.history();
    blocking(move || snapshot.save(&path))
        .await?
        .map_err(|e| CmdError::new("io", e.to_string()))?;
    Ok(Some(out))
}

/// Del más antiguo al más reciente.
#[tauri::command]
pub fn history_list(state: State<'_, AppState>) -> Result<Vec<EntryView>, CmdError> {
    let store = state.history.lock().map_err(poisoned)?;
    Ok(store.entries().iter().map(EntryView::from).collect())
}

/// Apunta un comando. Devuelve la entrada, o `null` si no se guarda (parece llevar un secreto).
#[tauri::command]
pub async fn history_add(
    state: State<'_, AppState>,
    entry: NewEntry,
) -> Result<Option<EntryView>, CmdError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    mutate(&state, |h| h.add(entry, now).map(EntryView::from)).await
}

#[tauri::command]
pub async fn history_remove(state: State<'_, AppState>, cmd: String) -> Result<(), CmdError> {
    mutate(&state, |h| {
        h.remove(&cmd);
        Some(())
    })
    .await?;
    Ok(())
}

#[tauri::command]
pub async fn history_clear(state: State<'_, AppState>) -> Result<(), CmdError> {
    mutate(&state, |h| {
        h.clear();
        Some(())
    })
    .await?;
    Ok(())
}

/// Historial de bash y zsh del usuario en el servidor. Abre (o reutiliza) el canal SFTP de la
/// sesión; no ejecuta nada. Lo leído no se guarda en este equipo.
#[tauri::command]
pub async fn history_remote(
    state: State<'_, AppState>,
    id: SessionId,
) -> Result<Vec<RemoteCommand>, CmdError> {
    let sftp = super::sftp::client(session(&state, id)?.as_ref()).await?;
    let home = sftp.home().await?;
    let mut text = String::new();
    for name in [".zsh_history", ".bash_history"] {
        // Lo normal es que falte uno de los dos.
        if let Ok(raw) = sftp
            .read_tail(&termx_sftp::join(&home, name), REMOTE_TAIL)
            .await
        {
            text.push_str(&String::from_utf8_lossy(&raw));
            text.push('\n');
        }
    }
    Ok(termx_history::parse_shell_history(&text))
}
