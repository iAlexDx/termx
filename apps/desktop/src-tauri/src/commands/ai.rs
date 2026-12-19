//! IA local opcional (Fase 4): interruptor maestro, detección de proveedores, copiloto.
//!
//! * Apagada (por defecto) no existe adaptador, cliente HTTP ni tarea: solo un `RwLock`
//!   con `Disabled` y estos ajustes en memoria. Ninguna sesión llama aquí por su cuenta.
//! * El copiloto **nunca ejecuta**: `ai_insert` escribe una sola línea sin `\r`/`\n` ni
//!   caracteres de control; el usuario es quien pulsa Enter.
//! * Compilado sin el feature `ai`, este módulo es un esqueleto que responde
//!   "no disponible" y el crate `termx-ai` ni siquiera entra en el binario.

use serde::Serialize;
use tauri::State;

use super::error::CmdError;
use crate::state::{AppState, SessionId};

#[cfg(feature = "ai")]
pub use enabled::*;

#[cfg(not(feature = "ai"))]
pub use disabled::*;

/// Estado que ve la UI (Ajustes → IA y panel copiloto).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    /// `false` = binario compilado sin IA.
    pub available: bool,
    pub enabled: bool,
    /// Encendiéndose al arrancar la app (ajuste guardado = encendida).
    pub starting: bool,
    pub settings: Option<serde_json::Value>,
    pub model: Option<String>,
    /// Modelos que ofrecía el proveedor la última vez que se encendió.
    pub models: Vec<String>,
    /// Último fallo al encender (p. ej. el proveedor no responde al arrancar).
    pub error: Option<CmdError>,
}

#[cfg(feature = "ai")]
mod enabled {
    use std::path::Path;
    use std::sync::Mutex;

    use serde::{Deserialize, Serialize};
    use termx_ai::{
        AiConfig, AiController, AiError, CopilotTask, DeviceContext, Language, ProviderInfo,
        ProviderKind, Risk, providers,
    };

    use super::*;
    use crate::commands::blocking;
    use crate::commands::session::session;

    /// Ajustes → IA, guardados en `ai.json`.
    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
    #[serde(rename_all = "camelCase", default)]
    pub struct AiSettings {
        pub enabled: bool,
        pub provider: ProviderKind,
        pub base_url: String,
        /// `None` = el primer modelo instalado.
        pub model: Option<String>,
        pub context_lines: usize,
    }

    impl Default for AiSettings {
        fn default() -> Self {
            Self {
                enabled: false,
                provider: ProviderKind::Ollama,
                base_url: providers::OLLAMA_DEFAULT_URL.into(),
                model: None,
                context_lines: 40,
            }
        }
    }

    impl AiSettings {
        pub fn load(path: &Path) -> Self {
            match std::fs::read(path) {
                Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                    tracing::error!(error = %e, "ai.json ilegible: IA apagada");
                    Self::default()
                }),
                Err(_) => Self::default(),
            }
        }

        pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(tmp, path)
        }

        pub(crate) fn config(&self) -> AiConfig {
            AiConfig {
                provider: self.provider,
                base_url: self.base_url.trim().to_string(),
                model: self.model.clone().filter(|m| !m.trim().is_empty()),
                context_lines: self.context_lines.clamp(5, 200),
            }
        }
    }

    /// Todo lo de la IA en el estado de la app.
    pub struct AiState {
        pub controller: AiController,
        settings: Mutex<AiSettings>,
        /// Modelos del proveedor activo, último error y si está arrancando.
        runtime: Mutex<(Vec<String>, Option<CmdError>, bool)>,
        save: tokio::sync::Mutex<()>,
    }

    impl AiState {
        pub fn load(path: &Path) -> Self {
            let settings = AiSettings::load(path);
            let starting = settings.enabled;
            Self {
                controller: AiController::default(),
                settings: Mutex::new(settings),
                runtime: Mutex::new((Vec::new(), None, starting)),
                save: tokio::sync::Mutex::new(()),
            }
        }

        pub fn settings(&self) -> AiSettings {
            self.settings.lock().map(|s| s.clone()).unwrap_or_default()
        }

        pub fn status(&self) -> AiStatus {
            let (models, error, starting) =
                self.runtime.lock().map(|r| r.clone()).unwrap_or_default();
            AiStatus {
                available: true,
                enabled: self.controller.is_enabled(),
                starting,
                settings: serde_json::to_value(self.settings()).ok(),
                model: self.controller.active_model(),
                models,
                error,
            }
        }

        fn set_runtime(&self, models: Option<Vec<String>>, error: Option<CmdError>) {
            if let Ok(mut r) = self.runtime.lock() {
                if let Some(m) = models {
                    r.0 = m;
                }
                r.1 = error;
                r.2 = false;
            }
        }

        async fn store(&self, path: &Path, settings: AiSettings) -> Result<(), CmdError> {
            let _guard = self.save.lock().await;
            if let Ok(mut s) = self.settings.lock() {
                *s = settings.clone();
            }
            let path = path.to_path_buf();
            blocking(move || settings.save(&path)).await??;
            Ok(())
        }

        /// Enciende con estos ajustes. Si falla, lo que hubiera encendido sigue igual.
        pub async fn enable(&self, path: &Path, mut settings: AiSettings) -> Result<(), CmdError> {
            match self.controller.enable(settings.config()).await {
                Ok(info) => {
                    settings.enabled = true;
                    self.set_runtime(Some(info.models), None);
                    self.store(path, settings).await
                }
                Err(e) => {
                    let e = CmdError::from(e);
                    self.set_runtime(None, Some(e.clone()));
                    Err(e)
                }
            }
        }

        pub async fn disable(&self, path: &Path) -> Result<(), CmdError> {
            self.controller.disable().await;
            self.set_runtime(Some(Vec::new()), None);
            let mut settings = self.settings();
            settings.enabled = false;
            self.store(path, settings).await
        }
    }

    impl From<AiError> for CmdError {
        fn from(e: AiError) -> Self {
            let code = match &e {
                AiError::Disabled => "aiDisabled",
                AiError::NonLocalEndpoint(_) => "aiNonLocal",
                AiError::InvalidUrl(_) => "aiBadUrl",
                AiError::Http(_) => "aiUnavailable",
                AiError::BadResponse(_) => "aiBadResponse",
                AiError::NoModels => "aiNoModels",
            };
            CmdError::new(code, e.to_string())
        }
    }

    /// Al arrancar: si el usuario la dejó encendida, se vuelve a encender en segundo plano.
    /// Apagada no se hace nada (ni siquiera se sondea el proveedor).
    pub fn restore(app: &tauri::AppHandle) {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let settings = state.ai.settings();
        // Sin licencia que incluya el copiloto, no se enciende al arrancar (queda apagada).
        if !settings.enabled || state.require(termx_license::Feature::AiCopilot).is_err() {
            return;
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<AppState>();
            let path = state.paths.ai();
            if let Err(e) = state.ai.enable(&path, settings).await {
                tracing::warn!(error = %e, "no se pudo encender la IA al arrancar");
            }
        });
    }

    #[tauri::command]
    pub fn ai_status(state: State<'_, AppState>) -> AiStatus {
        let mut status = state.ai.status();
        // Fuera de la edición: la UI no muestra el copiloto.
        status.available &= crate::edition::has(crate::edition::Capability::Ai);
        status
    }

    /// Sondea Ollama, LM Studio y llama.cpp en sus puertos por defecto (solo loopback).
    /// Solo cuando el usuario pulsa "Detectar".
    #[tauri::command]
    pub async fn ai_detect() -> Vec<ProviderInfo> {
        termx_ai::detect_local_providers().await
    }

    #[tauri::command]
    pub async fn ai_enable(
        state: State<'_, AppState>,
        settings: AiSettings,
    ) -> Result<AiStatus, CmdError> {
        crate::edition::require(crate::edition::Capability::Ai)?;
        state.require(termx_license::Feature::AiCopilot)?;
        state.ai.enable(&state.paths.ai(), settings).await?;
        Ok(state.ai.status())
    }

    #[tauri::command]
    pub async fn ai_disable(state: State<'_, AppState>) -> Result<AiStatus, CmdError> {
        state.ai.disable(&state.paths.ai()).await?;
        Ok(state.ai.status())
    }

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct SuggestedCommand {
        pub text: String,
        pub risk: Risk,
    }

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct CopilotContext {
        pub vendor: String,
        pub os: String,
        pub mode: String,
        pub hostname: Option<String>,
        pub lines: usize,
    }

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct CopilotAnswer {
        pub commands: Vec<SuggestedCommand>,
        pub explanation: String,
        pub risk: Risk,
        pub model: Option<String>,
        /// Lo que el copiloto sabía del equipo al responder.
        pub context: CopilotContext,
    }

    /// `"huawei"`, `"huawei_vrp"`, `"system"`… como los ve la UI.
    fn tag<T: Serialize>(v: &T) -> String {
        serde_json::to_value(v)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default()
    }

    /// Construye el contexto **en este momento** (fingerprint + últimas líneas) y pregunta.
    #[tauri::command]
    pub async fn ai_suggest(
        state: State<'_, AppState>,
        id: SessionId,
        task: CopilotTask,
        lang: Language,
    ) -> Result<CopilotAnswer, CmdError> {
        crate::edition::require(crate::edition::Capability::Ai)?;
        state.require(termx_license::Feature::AiCopilot)?;
        let ai = &state.ai.controller;
        if !ai.is_enabled() {
            return Err(AiError::Disabled.into());
        }
        let s = session(&state, id)?;
        let snap = s
            .snapshot(ai.context_lines())
            .await
            .ok_or_else(|| CmdError::new("notFound", "sesión cerrada"))?;
        let fp = &snap.fingerprint;
        let ctx = DeviceContext {
            vendor: format!("{:?}", fp.vendor),
            os: format!("{:?}", fp.os),
            mode: format!("{:?}", fp.mode),
            hostname: fp.hostname.clone(),
            recent_output: snap.recent_lines.clone(),
            language: lang,
        };
        let context = CopilotContext {
            vendor: tag(&fp.vendor),
            os: tag(&fp.os),
            mode: tag(&fp.mode),
            hostname: fp.hostname.clone(),
            lines: snap.recent_lines.len(),
        };
        let out = ai.suggest(ctx, task).await?;
        Ok(CopilotAnswer {
            commands: out
                .commands
                .into_iter()
                .zip(out.risks)
                .map(|(text, risk)| SuggestedCommand { text, risk })
                .collect(),
            explanation: out.explanation,
            risk: out.risk,
            model: ai.active_model(),
            context,
        })
    }

    /// Escribe el comando en la línea de la sesión **sin ejecutarlo**.
    #[tauri::command]
    pub async fn ai_insert(
        state: State<'_, AppState>,
        id: SessionId,
        text: String,
    ) -> Result<(), CmdError> {
        let line = termx_ai::insertable_line(&text)
            .ok_or_else(|| CmdError::new("invalid", "comando vacío"))?;
        session(&state, id)?.write(line.into_bytes()).await?;
        Ok(())
    }
}

#[cfg(all(test, feature = "ai"))]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_settings_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("termx-ai-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ai.json");
        let _ = std::fs::remove_file(&path);

        // Primera ejecución: sin archivo, apagada y sin nada en marcha.
        let st = AiState::load(&path);
        let status = st.status();
        assert!(status.available && !status.enabled && !status.starting);
        assert!(status.model.is_none());

        // Lo que el usuario guardó vuelve al arrancar (y entonces se marca "arrancando").
        let saved = AiSettings {
            enabled: true,
            provider: termx_ai::ProviderKind::LmStudio,
            base_url: "http://127.0.0.1:1234".into(),
            model: Some("qwen".into()),
            context_lines: 1000,
        };
        saved.save(&path).unwrap();
        let st = AiState::load(&path);
        assert_eq!(st.settings(), saved);
        assert!(st.status().starting);
        assert!(
            !st.status().enabled,
            "encender es asíncrono: aún no hay adaptador"
        );
        assert_eq!(saved.config().context_lines, 200);

        // Un archivo dañado no enciende nada.
        std::fs::write(&path, b"{no es json").unwrap();
        assert!(!AiState::load(&path).settings().enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(not(feature = "ai"))]
mod disabled {
    use super::*;

    fn not_built() -> CmdError {
        CmdError::new("aiNotBuilt", "esta compilación de TermX no incluye IA")
    }

    pub fn restore(_app: &tauri::AppHandle) {}

    #[tauri::command]
    pub fn ai_status() -> AiStatus {
        AiStatus {
            available: false,
            enabled: false,
            starting: false,
            settings: None,
            model: None,
            models: Vec::new(),
            error: None,
        }
    }

    #[tauri::command]
    pub async fn ai_detect() -> Vec<()> {
        Vec::new()
    }

    #[tauri::command]
    pub async fn ai_enable(settings: serde_json::Value) -> Result<AiStatus, CmdError> {
        let _ = settings;
        Err(not_built())
    }

    #[tauri::command]
    pub async fn ai_disable() -> Result<AiStatus, CmdError> {
        Ok(ai_status())
    }

    #[tauri::command]
    pub async fn ai_suggest(
        state: State<'_, AppState>,
        id: SessionId,
        task: serde_json::Value,
        lang: String,
    ) -> Result<(), CmdError> {
        let _ = (state, id, task, lang);
        Err(not_built())
    }

    #[tauri::command]
    pub async fn ai_insert(
        state: State<'_, AppState>,
        id: SessionId,
        text: String,
    ) -> Result<(), CmdError> {
        let _ = (state, id, text);
        Err(not_built())
    }
}
