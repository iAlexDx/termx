//! Logs de sesión: ajuste global (`logging.json`) y cómo se combina con lo que fijan
//! carpetas y sesiones.
//!
//! ```text
//!  global (logging.json) ◄── carpeta ◄── subcarpeta ◄── sesión
//!  cada campo se toma del más cercano a la sesión que lo fije
//! ```

use std::path::{Path, PathBuf};

use chrono::Local;
use serde::{Deserialize, Serialize};
use tauri::State;
use termx_profiles::Resolved;
use termx_session::log::{LineEnding, LogConfig, LogNameError, OnExists, StampFormat};
use termx_session::{LogOptions, NameVars};

use super::session::expand_home;
use super::{blocking, error::CmdError};
use crate::state::AppState;

impl From<LogNameError> for CmdError {
    fn from(e: LogNameError) -> Self {
        CmdError::new(e.code(), e.to_string())
    }
}

fn lock_err<T>(_: T) -> CmdError {
    CmdError::internal("lock de logs envenenado")
}

fn line_ending(v: &str) -> Option<LineEnding> {
    match v {
        "lf" => Some(LineEnding::Lf),
        "crlf" => Some(LineEnding::Crlf),
        _ => None,
    }
}

fn on_exists(v: &str) -> Option<OnExists> {
    match v {
        "unique" => Some(OnExists::Unique),
        "append" => Some(OnExists::Append),
        "overwrite" => Some(OnExists::Overwrite),
        _ => None,
    }
}

/// Ajuste global + lo que fijen carpetas y sesión.
pub fn effective(global: &LogConfig, r: &Resolved) -> LogConfig {
    let o = &r.log;
    let mut c = global.clone();
    c.enabled = r.logging.unwrap_or(global.enabled);
    if let Some(d) = &r.log_dir {
        c.dir = d.clone();
    }
    if let Some(v) = &o.file_name {
        c.file_name = v.clone();
    }
    if let Some(v) = &o.name_rewrite {
        c.name_regex = v.pattern.clone();
        c.name_replace = v.replace.clone();
    }
    if let Some(v) = o.timestamps {
        c.timestamps = v;
    }
    if let Some(v) = &o.timestamp_format {
        c.timestamp_format = v.clone();
    }
    if let Some(v) = o.raw {
        c.raw = v;
    }
    if let Some(v) = o.notes {
        c.notes = v;
    }
    if let Some(v) = o.line_ending.as_deref().and_then(line_ending) {
        c.line_ending = v;
    }
    if let Some(v) = o.on_exists.as_deref().and_then(on_exists) {
        c.on_exists = v;
    }
    if let Some(v) = o.max_size_mb {
        c.max_size_mb = v;
    }
    c
}

/// Variables del nombre para una sesión guardada.
pub fn profile_vars(r: &Resolved) -> NameVars {
    NameVars {
        session: r.name.clone(),
        host: if r.host.is_empty() {
            r.serial
                .as_ref()
                .map(|s| s.port.clone())
                .unwrap_or_default()
        } else {
            r.host.clone()
        },
        user: r.username.clone().unwrap_or_default(),
        port: (r.protocol != termx_profiles::Protocol::Serial).then_some(r.port),
        protocol: r.protocol.as_str().to_string(),
        folders: r.path.clone(),
    }
}

/// Carpeta efectiva: la del ajuste, o la de TermX.
pub fn log_dir(cfg: &LogConfig, default_dir: &Path) -> PathBuf {
    let d = cfg.dir.trim();
    if d.is_empty() {
        default_dir.to_path_buf()
    } else {
        expand_home(d)
    }
}

/// Opciones del log si la sesión registra; error si la plantilla o la regex fallan.
pub fn log_options(
    cfg: &LogConfig,
    vars: &NameVars,
    default_dir: &Path,
) -> Result<Option<LogOptions>, CmdError> {
    if !cfg.enabled {
        return Ok(None);
    }
    Ok(Some(cfg.options(&log_dir(cfg, default_dir), vars)?))
}

#[tauri::command]
pub fn logging_get(state: State<'_, AppState>) -> Result<LogConfig, CmdError> {
    state.logging.read().map(|c| c.clone()).map_err(lock_err)
}

#[tauri::command]
pub async fn logging_set(
    state: State<'_, AppState>,
    config: LogConfig,
) -> Result<LogConfig, CmdError> {
    config.validate()?;
    let path = state.paths.logging();
    let to_save = config.clone();
    blocking(move || to_save.save(&path))
        .await?
        .map_err(|e| CmdError::new("io", e.to_string()))?;
    *state.logging.write().map_err(lock_err)? = config.clone();
    Ok(config)
}

/// Datos de ejemplo para la vista previa (la UI pone los de la sesión que se edita).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PreviewSample {
    pub session: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub protocol: String,
    pub folders: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogPreview {
    /// Ruta completa que tendría el log ahora.
    pub path: String,
    /// Prefijo de la primera línea (vacío sin marcas de tiempo).
    pub stamp: String,
}

#[tauri::command]
pub fn logging_preview(
    state: State<'_, AppState>,
    config: LogConfig,
    sample: PreviewSample,
) -> Result<LogPreview, CmdError> {
    let vars = NameVars {
        session: sample.session,
        host: sample.host,
        user: sample.user,
        port: sample.port,
        protocol: sample.protocol,
        folders: sample.folders,
    };
    let now = Local::now();
    let name = config.preview(&vars, now)?;
    let path = log_dir(&config, &state.paths.logs()).join(name);
    let stamp = if config.timestamps {
        StampFormat::parse(&config.timestamp_format).render(&now, 1)
    } else {
        String::new()
    };
    Ok(LogPreview {
        path: path.display().to_string(),
        stamp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use termx_profiles::{NameRewrite, NodeKind, ProfileStore, Settings};

    #[test]
    fn global_then_folder_then_session() {
        let mut store = ProfileStore::default();
        let folder = store
            .add(
                None,
                NodeKind::Folder,
                "ACME",
                Settings {
                    log_file_name: Some("%f/%H_%Y.log".into()),
                    log_line_ending: Some("crlf".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let id = store
            .add(
                Some(&folder),
                NodeKind::Session,
                "rt 01",
                Settings {
                    host: Some("rt01.acme.com".into()),
                    log_name_rewrite: Some(NameRewrite {
                        pattern: r"\.acme\.com".into(),
                        replace: String::new(),
                    }),
                    log_on_exists: Some("append".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let global = LogConfig {
            enabled: true,
            dir: "/var/log/termx".into(),
            raw: true,
            ..LogConfig::default()
        };
        let r = store.resolve(&id).unwrap();
        let c = effective(&global, &r);
        assert!(c.enabled && c.raw, "lo que nadie cambia viene del global");
        assert_eq!(c.line_ending, LineEnding::Crlf);
        assert_eq!(c.on_exists, OnExists::Append);
        let opts = log_options(&c, &profile_vars(&r), Path::new("/data/logs"))
            .unwrap()
            .unwrap();
        let year = Local::now().format("%Y").to_string();
        assert_eq!(
            opts.path,
            Path::new("/var/log/termx/ACME").join(format!("rt01_{year}.log"))
        );
    }

    #[test]
    fn profile_can_turn_off_a_global_log() {
        let mut store = ProfileStore::default();
        let id = store
            .add(
                None,
                NodeKind::Session,
                "lab",
                Settings {
                    host: Some("lab".into()),
                    logging: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        let global = LogConfig {
            enabled: true,
            ..LogConfig::default()
        };
        let c = effective(&global, &store.resolve(&id).unwrap());
        assert!(
            log_options(&c, &NameVars::default(), Path::new("/l"))
                .unwrap()
                .is_none()
        );
    }
}
