//! Scripts Lua y Python contra una sesión (función Pro). Se guardan en `scripts/` dentro del
//! directorio de datos; los eventos de una ejecución llegan por un `Channel` ordenado.

use std::sync::Arc;

use bytes::Bytes;
use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;
use termx_license::Feature;
use termx_scripting::{Language, Limits, ScriptEvent, ScriptHost, SessionInfo};
use tokio::sync::{broadcast, mpsc};

use super::error::CmdError;
use super::session::session;
use crate::state::{AppState, LiveSession, SessionId};

const MAX_SCRIPT: u64 = 1024 * 1024;

const EXAMPLES: &[(&str, &str)] = &[
    (
        "interfaces-caidas.lua",
        include_str!("../../scripts/interfaces-caidas.lua"),
    ),
    ("version.py", include_str!("../../scripts/version.py")),
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFile {
    pub name: String,
    pub language: Language,
    pub size: u64,
}

/// La sesión vista por un script: escribe como el teclado y lee la salida cruda.
struct Host {
    session: Arc<LiveSession>,
    name: String,
}

#[async_trait::async_trait]
impl ScriptHost for Host {
    async fn send(&self, data: Bytes) -> Result<(), String> {
        self.session.write(data).await.map_err(|e| e.to_string())
    }
    fn subscribe(&self) -> broadcast::Receiver<Bytes> {
        self.session.subscribe_output()
    }
    fn info(&self) -> SessionInfo {
        let fp = self.session.fingerprint();
        let id = |v: serde_json::Value| v.as_str().map(str::to_string);
        SessionInfo {
            name: self.name.clone(),
            protocol: self.session.protocol().as_str().to_string(),
            vendor: serde_json::to_value(fp.vendor).ok().and_then(id),
            mode: serde_json::to_value(fp.mode).ok().and_then(id),
            hostname: fp.hostname,
        }
    }
}

fn check_name(name: &str) -> Result<Language, CmdError> {
    let bad = name.is_empty()
        || name.len() > 120
        || name.starts_with('.')
        || name.contains(['/', '\\', ':', '\0']);
    match Language::from_file_name(name) {
        Some(l) if !bad => Ok(l),
        _ => Err(CmdError::new(
            "scriptName",
            "nombre de script inválido (debe terminar en .lua o .py, sin carpetas)",
        )),
    }
}

/// Crea la carpeta con los ejemplos la primera vez.
fn ensure_dir(state: &AppState) -> Result<std::path::PathBuf, CmdError> {
    let dir = state.paths.scripts();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        for (name, text) in EXAMPLES {
            std::fs::write(dir.join(name), text)?;
        }
    }
    Ok(dir)
}

#[tauri::command]
pub fn scripts_list(state: State<'_, AppState>) -> Result<Vec<ScriptFile>, CmdError> {
    let dir = ensure_dir(&state)?;
    let mut out: Vec<ScriptFile> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let language = check_name(&name).ok()?;
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            Some(ScriptFile {
                name,
                language,
                size: meta.len(),
            })
        })
        .collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    Ok(out)
}

#[tauri::command]
pub fn script_read(state: State<'_, AppState>, name: String) -> Result<String, CmdError> {
    check_name(&name)?;
    let path = ensure_dir(&state)?.join(&name);
    if std::fs::metadata(&path)?.len() > MAX_SCRIPT {
        return Err(CmdError::new("scriptTooBig", "script demasiado grande"));
    }
    Ok(std::fs::read_to_string(path)?)
}

#[tauri::command]
pub fn script_save(
    state: State<'_, AppState>,
    name: String,
    content: String,
) -> Result<Vec<ScriptFile>, CmdError> {
    crate::edition::require(crate::edition::Capability::Scripting)?;
    check_name(&name)?;
    if content.len() as u64 > MAX_SCRIPT {
        return Err(CmdError::new("scriptTooBig", "script demasiado grande"));
    }
    std::fs::write(ensure_dir(&state)?.join(&name), content)?;
    scripts_list(state)
}

#[tauri::command]
pub fn script_delete(
    state: State<'_, AppState>,
    name: String,
) -> Result<Vec<ScriptFile>, CmdError> {
    check_name(&name)?;
    std::fs::remove_file(ensure_dir(&state)?.join(&name))?;
    scripts_list(state)
}

/// Nombre libre en la carpeta de scripts: `x.lua`, `x-2.lua`, `x-3.lua`…
fn free_name(dir: &std::path::Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..)
        .map(|n| format!("{stem}-{n}.{ext}"))
        .find(|c| !dir.join(c).exists())
        .expect("rango infinito")
}

/// Importa archivos .lua / .py del equipo. El lenguaje sale de la extensión; si el nombre ya
/// existe se guarda con otro (`-2`, `-3`…). Devuelve los nombres con que quedaron.
#[tauri::command]
pub fn scripts_import(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<String>, CmdError> {
    crate::edition::require(crate::edition::Capability::Scripting)?;
    let dir = ensure_dir(&state)?;
    let mut out = Vec::new();
    for p in paths {
        let path = std::path::Path::new(&p);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        check_name(&name)?;
        if std::fs::metadata(path)?.len() > MAX_SCRIPT {
            return Err(CmdError::new("scriptTooBig", "script demasiado grande"));
        }
        let text = std::fs::read_to_string(path)?;
        let dest = free_name(&dir, &name);
        std::fs::write(dir.join(&dest), text)?;
        out.push(dest);
    }
    Ok(out)
}

/// Exporta un script a la ruta que eligió el usuario.
#[tauri::command]
pub fn script_export(
    state: State<'_, AppState>,
    name: String,
    dest: String,
) -> Result<(), CmdError> {
    check_name(&name)?;
    std::fs::copy(ensure_dir(&state)?.join(&name), dest)?;
    Ok(())
}

/// Versión del Python que se usaría (`None` = no hay).
#[tauri::command]
pub async fn scripts_python() -> Option<String> {
    termx_scripting::find_python(None).await.map(|(_, _, v)| v)
}

/// Arranca `source` contra la sesión `id`. Devuelve el id de la ejecución.
#[tauri::command]
pub async fn script_run(
    state: State<'_, AppState>,
    id: SessionId,
    name: String,
    language: Language,
    source: String,
    on_event: Channel<ScriptEvent>,
) -> Result<u32, CmdError> {
    crate::edition::require(crate::edition::Capability::Scripting)?;
    state.require(Feature::Scripting)?;
    let s = session(&state, id)?;
    let host = Arc::new(Host {
        session: s,
        name: name.clone(),
    });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let run = termx_scripting::run(language, source, host, Limits::default(), tx);
    let run_id = state.add_script_run(run);
    // Reenvío de eventos a la UI; al terminar, se olvida la ejecución.
    let app_state = state.inner().scripts_handle();
    tauri::async_runtime::spawn(async move {
        while let Some(ev) = rx.recv().await {
            let last = matches!(ev, ScriptEvent::Finished { .. });
            let _ = on_event.send(ev);
            if last {
                break;
            }
        }
        app_state.remove(run_id);
    });
    tracing::info!(script = %name, session = id, "script iniciado");
    Ok(run_id)
}

#[tauri::command]
pub fn script_cancel(state: State<'_, AppState>, run: u32) {
    state.cancel_script_run(run);
}

#[cfg(test)]
mod tests {
    use super::free_name;

    #[test]
    fn free_name_adds_a_suffix_when_taken() {
        let dir = std::env::temp_dir().join(format!("termx-free-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "a.lua"), "a.lua");
        std::fs::write(dir.join("a.lua"), "").unwrap();
        assert_eq!(free_name(&dir, "a.lua"), "a-2.lua");
        std::fs::write(dir.join("a-2.lua"), "").unwrap();
        assert_eq!(free_name(&dir, "a.lua"), "a-3.lua");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
