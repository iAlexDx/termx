//! Gestión de `known_hosts` desde la UI.

use serde::Serialize;
use tauri::State;

use super::{blocking, error::CmdError};
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownHostDto {
    pub line: usize,
    pub hosts: String,
    pub algorithm: String,
    pub fingerprint: String,
}

#[tauri::command]
pub async fn known_hosts_list(state: State<'_, AppState>) -> Result<Vec<KnownHostDto>, CmdError> {
    let kh = state.known_hosts.clone();
    let entries = blocking(move || kh.entries()).await??;
    Ok(entries
        .into_iter()
        .map(|e| KnownHostDto {
            line: e.line,
            hosts: e.hosts,
            algorithm: e.algorithm,
            fingerprint: e.fingerprint,
        })
        .collect())
}

#[tauri::command]
pub async fn known_hosts_remove(state: State<'_, AppState>, line: usize) -> Result<bool, CmdError> {
    let kh = state.known_hosts.clone();
    Ok(blocking(move || kh.remove_line(line)).await??)
}
