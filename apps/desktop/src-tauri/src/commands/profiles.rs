//! Árbol de sesiones guardadas. Cada cambio se guarda en disco al momento.

use tauri::State;
use termx_profiles::{Node, NodeKind, ProfileStore, Resolved, SearchHit, Settings};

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

fn sessions(store: &ProfileStore) -> usize {
    store
        .nodes()
        .iter()
        .filter(|n| n.kind == NodeKind::Session)
        .count()
}

/// Error `limitProfiles` si el árbol pasa del tope de sesiones guardadas (Lite sin licencia).
fn check_profiles(max: Option<u32>, store: &ProfileStore) -> Result<(), CmdError> {
    match max {
        Some(max) if sessions(store) > max as usize => Err(CmdError::limit("limitProfiles", max)),
        _ => Ok(()),
    }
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
    let max = state.limits().profiles;
    mutate(&state, |s| {
        if kind == NodeKind::Session
            && let Some(max) = max
            && sessions(s) >= max as usize
        {
            return Err(CmdError::limit("limitProfiles", max));
        }
        Ok(s.add(parent.as_deref(), kind, &name, settings)?)
    })
    .await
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
    let max = state.limits().profiles;
    mutate(&state, |s| {
        // Duplicar una carpeta copia todas sus sesiones: se prueba sobre una copia.
        let mut next = s.clone();
        let out = next.duplicate(&id)?;
        check_profiles(max, &next)?;
        *s = next;
        Ok(out)
    })
    .await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicar_una_carpeta_respeta_el_tope_de_sesiones() {
        let mut s = ProfileStore::default();
        let dir = s
            .add(None, NodeKind::Folder, "Core", Settings::default())
            .unwrap();
        for name in ["r1", "r2"] {
            s.add(Some(&dir), NodeKind::Session, name, Settings::default())
                .unwrap();
        }
        assert_eq!(sessions(&s), 2);
        assert!(check_profiles(Some(2), &s).is_ok());
        let mut next = s.clone();
        next.duplicate(&dir).unwrap();
        let err = check_profiles(Some(3), &next).unwrap_err();
        assert_eq!((err.code, err.limit), ("limitProfiles", Some(3)));
        assert!(check_profiles(None, &next).is_ok());
    }
}
