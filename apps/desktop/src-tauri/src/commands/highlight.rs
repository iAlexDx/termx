//! Resaltado en tiempo real: configuración global. Cada cambio se guarda en disco y
//! llega al momento a todas las sesiones abiertas (canal `watch` de reglas compiladas).

use std::sync::Arc;

use serde::Serialize;
use tauri::State;
use termx_highlight::{ConfigError, CustomRuleInput, HighlightConfig, PatternError, RuleView};

use super::{blocking, error::CmdError};
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightState {
    pub enabled: bool,
    pub rules: Vec<RuleView>,
}

impl From<ConfigError> for CmdError {
    fn from(e: ConfigError) -> Self {
        let code = match &e {
            ConfigError::EmptyName => "invalid",
            ConfigError::Pattern(PatternError::Empty) => "patternEmpty",
            ConfigError::Pattern(PatternError::MatchesEmpty) => "patternMatchesEmpty",
            ConfigError::Pattern(PatternError::Invalid(_)) => "patternInvalid",
            ConfigError::NotFound => "notFound",
            ConfigError::Builtin => "invalid",
            ConfigError::Io(_) | ConfigError::Json(_) => "io",
        };
        let message = match e {
            ConfigError::Pattern(PatternError::Invalid(detail)) => detail,
            other => other.to_string(),
        };
        CmdError::new(code, message)
    }
}

fn view(cfg: &HighlightConfig) -> HighlightState {
    HighlightState {
        enabled: cfg.enabled,
        rules: cfg.view(),
    }
}

/// Cambia la configuración, la guarda y publica las reglas nuevas a las sesiones.
async fn mutate(
    state: &AppState,
    f: impl FnOnce(&mut HighlightConfig) -> Result<(), CmdError>,
) -> Result<HighlightState, CmdError> {
    let _save = state.highlight_save.lock().await;
    let snapshot = {
        let mut cfg = state
            .highlight
            .lock()
            .map_err(|_| CmdError::internal("lock de resaltado envenenado"))?;
        f(&mut cfg)?;
        cfg.clone()
    };
    let path = state.paths.highlight();
    let to_save = snapshot.clone();
    blocking(move || to_save.save(&path)).await??;
    // Compilar fuera del lock; las sesiones recogen el Arc nuevo en su próximo lote.
    let rules = blocking({
        let cfg = snapshot.clone();
        move || cfg.rule_set()
    })
    .await?;
    state.highlight_rules.send_replace(Arc::new(rules));
    Ok(view(&snapshot))
}

#[tauri::command]
pub fn highlight_get(state: State<'_, AppState>) -> Result<HighlightState, CmdError> {
    state
        .highlight
        .lock()
        .map(|c| view(&c))
        .map_err(|_| CmdError::internal("lock de resaltado envenenado"))
}

/// Interruptor general.
#[tauri::command]
pub async fn highlight_set_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<HighlightState, CmdError> {
    mutate(&state, |c| {
        c.enabled = enabled;
        Ok(())
    })
    .await
}

/// Enciende o apaga una regla (de serie o propia).
#[tauri::command]
pub async fn highlight_toggle_rule(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<HighlightState, CmdError> {
    mutate(&state, |c| Ok(c.set_enabled(&id, enabled)?)).await
}

/// Crea (`id` vacío) o actualiza una regla propia.
#[tauri::command]
pub async fn highlight_save_rule(
    state: State<'_, AppState>,
    id: Option<String>,
    rule: CustomRuleInput,
) -> Result<HighlightState, CmdError> {
    mutate(&state, |c| {
        c.save_custom(id.as_deref().filter(|i| !i.is_empty()), rule)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn highlight_delete_rule(
    state: State<'_, AppState>,
    id: String,
) -> Result<HighlightState, CmdError> {
    mutate(&state, |c| Ok(c.remove_custom(&id)?)).await
}

/// Comprueba un patrón mientras se escribe (sin guardar nada).
#[tauri::command]
pub fn highlight_check_pattern(pattern: String, ignore_case: bool) -> Result<(), CmdError> {
    termx_highlight::validate_pattern(&pattern, ignore_case)
        .map_err(|e| ConfigError::Pattern(e).into())
}
