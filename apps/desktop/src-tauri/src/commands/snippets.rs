//! Snippets de la barra inferior. Cada cambio se guarda en disco al momento.

use tauri::State;
use termx_profiles::snippets::{Snippet, SnippetInput, SnippetStore};

use super::{blocking, error::CmdError};
use crate::state::AppState;

async fn mutate<T>(
    state: &AppState,
    f: impl FnOnce(&mut SnippetStore) -> Result<T, CmdError>,
) -> Result<(T, Vec<Snippet>), CmdError> {
    let _save = state.snippets_save.lock().await;
    let (out, snapshot) = {
        let mut store = state
            .snippets
            .lock()
            .map_err(|_| CmdError::internal("lock de snippets envenenado"))?;
        let out = f(&mut store)?;
        (out, store.clone())
    };
    let list = snapshot.list().to_vec();
    let path = state.paths.snippets();
    blocking(move || snapshot.save(&path)).await??;
    Ok((out, list))
}

#[tauri::command]
pub fn snippets_list(state: State<'_, AppState>) -> Result<Vec<Snippet>, CmdError> {
    state
        .snippets
        .lock()
        .map(|s| s.list().to_vec())
        .map_err(|_| CmdError::internal("lock de snippets envenenado"))
}

/// Crea (`id` vacío) o actualiza. Devuelve la lista completa.
#[tauri::command]
pub async fn snippet_save(
    state: State<'_, AppState>,
    id: Option<String>,
    snippet: SnippetInput,
) -> Result<Vec<Snippet>, CmdError> {
    let max = state.limits().snippets;
    let (_, list) = mutate(&state, |s| match id.filter(|i| !i.is_empty()) {
        Some(id) => Ok(s.update(&id, snippet)?),
        None => {
            if let Some(max) = max
                && s.list().len() >= max as usize
            {
                return Err(CmdError::limit("limitSnippets", max));
            }
            s.add(snippet).map(|_| ()).map_err(Into::into)
        }
    })
    .await?;
    Ok(list)
}

#[tauri::command]
pub async fn snippet_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<Snippet>, CmdError> {
    Ok(mutate(&state, |s| Ok(s.remove(&id)?)).await?.1)
}

#[tauri::command]
pub async fn snippet_move(
    state: State<'_, AppState>,
    id: String,
    index: usize,
) -> Result<Vec<Snippet>, CmdError> {
    Ok(mutate(&state, |s| Ok(s.move_to(&id, index)?)).await?.1)
}
