//! Multi-Exec: el mismo comando (o el teclado en espejo) a varias sesiones a la vez.
//! `multi_exec_check` evalúa antes de enviar; `multi_exec_send` escribe en paralelo y
//! devuelve el resultado de cada sesión (una que falle no frena a las demás).

use serde::Serialize;
use tauri::State;
use termx_session::multiexec::{Assessment, Destination, assess};

use super::error::CmdError;
use crate::state::{AppState, SessionId};

/// Avisos para enviar `command` a `ids` según el último fingerprint de cada sesión.
/// `command` vacío = modo teclado espejo (solo se valoran los destinos).
#[tauri::command]
pub fn multi_exec_check(
    state: State<'_, AppState>,
    ids: Vec<SessionId>,
    command: String,
) -> Assessment {
    let sessions = state.get_many(&ids);
    let fps: Vec<_> = sessions
        .iter()
        .map(|(id, s)| (*id, s.fingerprint()))
        .collect();
    let destinations: Vec<Destination<'_>> = fps
        .iter()
        .map(|(id, fp)| Destination {
            id: *id,
            fingerprint: fp,
        })
        .collect();
    assess(&command, &destinations)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    pub id: SessionId,
    pub error: Option<CmdError>,
}

/// Escribe `data` en todas las sesiones a la vez.
#[tauri::command]
pub async fn multi_exec_send(
    state: State<'_, AppState>,
    ids: Vec<SessionId>,
    data: String,
) -> Result<Vec<SendResult>, CmdError> {
    // Multi-Exec es Pro (incluido el teclado espejo, que también pasa por aquí).
    crate::edition::require(crate::edition::Capability::MultiExec)?;
    state.require(termx_license::Feature::MultiExec)?;
    let sessions = state.get_many(&ids);
    let bytes = bytes::Bytes::from(data.into_bytes());
    let mut writes = tokio::task::JoinSet::new();
    for (id, s) in sessions {
        let bytes = bytes.clone(); // un contador de referencias, sin copiar
        writes.spawn(async move {
            let error = s.write(bytes).await.err().map(CmdError::from);
            SendResult { id, error }
        });
    }
    let mut out = Vec::with_capacity(ids.len());
    while let Some(r) = writes.join_next().await {
        if let Ok(r) = r {
            out.push(r);
        }
    }
    out.sort_by_key(|r| ids.iter().position(|i| *i == r.id));
    // Las que ya no existen (pestaña cerrada entretanto) se informan como tales.
    for id in &ids {
        if !out.iter().any(|r| r.id == *id) {
            out.push(SendResult {
                id: *id,
                error: Some(CmdError::new("notFound", "sesión no encontrada")),
            });
        }
    }
    Ok(out)
}
