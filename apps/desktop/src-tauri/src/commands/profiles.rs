//! Árbol de sesiones guardadas. Cada cambio se guarda en disco al momento.

use tauri::State;
use termx_profiles::{ImportItem, Node, NodeKind, ProfileStore, Resolved, SearchHit, Settings};

use super::{blocking, error::CmdError};
use crate::state::AppState;

/// Aplica `f` al árbol y, si tuvo éxito, lo guarda fuera del runtime async.
async fn mutate<T>(
    state: &AppState,
    f: impl FnOnce(&mut ProfileStore) -> Result<T, CmdError>,
) -> Result<T, CmdError> {
    // Serializa "cambiar + guardar": dos cambios seguidos nunca se escriben desordenados.
    let _save = state.profiles_save.lock().await;
    let (out, snapshot) = {
        let mut store = state
            .profiles
            .lock()
            .map_err(|_| CmdError::internal("lock de perfiles envenenado"))?;
        let out = f(&mut store)?;
        (out, store.clone())
    };
    let path = state.paths.profiles();
    blocking(move || snapshot.save(&path)).await??;
    Ok(out)
}

fn read<T>(state: &AppState, f: impl FnOnce(&ProfileStore) -> T) -> Result<T, CmdError> {
    let store = state
        .profiles
        .lock()
        .map_err(|_| CmdError::internal("lock de perfiles envenenado"))?;
    Ok(f(&store))
}

#[tauri::command]
pub fn profiles_list(state: State<'_, AppState>) -> Result<Vec<Node>, CmdError> {
    read(&state, |s| s.nodes().to_vec())
}

#[tauri::command]
pub async fn profile_add(
    state: State<'_, AppState>,
    parent: Option<String>,
    kind: NodeKind,
    name: String,
    settings: Settings,
) -> Result<String, CmdError> {
    mutate(&state, |s| {
        Ok(s.add(parent.as_deref(), kind, &name, settings)?)
    })
    .await
}

/// Importación en lote: todo o nada y un solo guardado. Devuelve (creadas, actualizadas).
#[tauri::command]
pub async fn profiles_import(
    state: State<'_, AppState>,
    base: Option<String>,
    items: Vec<ImportItem>,
) -> Result<(usize, usize), CmdError> {
    mutate(&state, |s| Ok(s.import(base.as_deref(), items)?)).await
}

#[tauri::command]
pub async fn profile_update(
    state: State<'_, AppState>,
    id: String,
    name: String,
    settings: Settings,
    notes: String,
) -> Result<(), CmdError> {
    mutate(&state, |s| Ok(s.update(&id, &name, settings, notes)?)).await
}

#[tauri::command]
pub async fn profile_move(
    state: State<'_, AppState>,
    id: String,
    parent: Option<String>,
    index: Option<usize>,
) -> Result<(), CmdError> {
    mutate(&state, |s| {
        Ok(s.move_node(&id, parent.as_deref(), index)?)
    })
    .await
}

#[tauri::command]
pub async fn profile_delete(state: State<'_, AppState>, id: String) -> Result<usize, CmdError> {
    mutate(&state, |s| Ok(s.remove(&id)?)).await
}

#[tauri::command]
pub async fn profile_duplicate(state: State<'_, AppState>, id: String) -> Result<String, CmdError> {
    mutate(&state, |s| Ok(s.duplicate(&id)?)).await
}

#[tauri::command]
pub fn profile_resolve(state: State<'_, AppState>, id: String) -> Result<Resolved, CmdError> {
    read(&state, |s| s.resolve(&id))?.map_err(Into::into)
}

#[tauri::command]
pub fn profiles_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchHit>, CmdError> {
    read(&state, |s| s.search(&query, limit.unwrap_or(20)))
}
