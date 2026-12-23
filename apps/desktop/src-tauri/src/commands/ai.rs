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
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    use serde::{Deserialize, Serialize};
    use tauri::{Emitter, Manager};
    use termx_ai::engine::{self, CancelFlag, CatalogModel, EngineConfig, EngineError};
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
        /// `None` = el primer modelo instalado. Con el motor integrado, el archivo `.gguf`.
        pub model: Option<String>,
        pub context_lines: usize,
    }

    impl Default for AiSettings {
        fn default() -> Self {
            Self {
                enabled: false,
                // El motor integrado: no hay que instalar nada aparte.
                provider: ProviderKind::Builtin,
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
                engine: None,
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
        /// `llama-server` incluido en el instalador (`None` = esta instalación no lo trae).
        server: OnceLock<Option<PathBuf>>,
        models_dir: PathBuf,
        /// Descarga de modelo en curso.
        download: Mutex<Option<(DownloadProgress, CancelFlag)>>,
    }

    /// Progreso de la descarga de un modelo (evento `ai-download` y `ai_engine`).
    #[derive(Debug, Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct DownloadProgress {
        pub id: String,
        pub done: u64,
        pub total: u64,
        /// `running`, `done`, `cancelled` o `error`.
        pub state: &'static str,
        pub error: Option<CmdError>,
    }

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct CatalogEntry {
        #[serde(flatten)]
        pub model: CatalogModel,
        pub installed: bool,
    }

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct InstalledModel {
        pub file: String,
        pub size: u64,
    }

    /// Motor integrado: si viene incluido, qué modelos hay y qué se está descargando.
    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct EngineInfo {
        pub bundled: bool,
        pub catalog: Vec<CatalogEntry>,
        pub installed: Vec<InstalledModel>,
        pub download: Option<DownloadProgress>,
        pub models_dir: String,
    }

    impl AiState {
        pub fn load(path: &Path, models_dir: PathBuf) -> Self {
            let settings = AiSettings::load(path);
            let starting = settings.enabled;
            Self {
                controller: AiController::default(),
                settings: Mutex::new(settings),
                runtime: Mutex::new((Vec::new(), None, starting)),
                save: tokio::sync::Mutex::new(()),
                server: OnceLock::new(),
                models_dir,
                download: Mutex::new(None),
            }
        }

        pub fn engine_log(&self) -> PathBuf {
            self.models_dir.join("engine.log")
        }

        fn server(&self) -> Option<PathBuf> {
            self.server.get().cloned().flatten()
        }

        pub fn engine_info(&self) -> EngineInfo {
            let installed = engine::installed_models(&self.models_dir);
            EngineInfo {
                bundled: self.server().is_some(),
                catalog: engine::CATALOG
                    .iter()
                    .map(|m| CatalogEntry {
                        model: *m,
                        installed: installed.iter().any(|(f, _)| f == m.file),
                    })
                    .collect(),
                installed: installed
                    .into_iter()
                    .map(|(file, size)| InstalledModel { file, size })
                    .collect(),
                download: self
                    .download
                    .lock()
                    .ok()
                    .and_then(|d| d.as_ref().map(|(p, _)| p.clone())),
                models_dir: self.models_dir.display().to_string(),
            }
        }

        /// Ajustes → configuración del controlador. Con el motor integrado resuelve el
        /// ejecutable y el modelo: el elegido, si no el recomendado, si no el primero instalado.
        fn resolve(&self, settings: &AiSettings) -> Result<AiConfig, CmdError> {
            let mut cfg = settings.config();
            if settings.provider != ProviderKind::Builtin {
                return Ok(cfg);
            }
            let server = self
                .server()
                .ok_or(AiError::Engine(EngineError::NoServer))?;
            let installed = engine::installed_models(&self.models_dir);
            let chosen = cfg
                .model
                .take()
                .filter(|m| installed.iter().any(|(f, _)| f == m))
                .or_else(|| {
                    engine::CATALOG
                        .iter()
                        .filter(|m| installed.iter().any(|(f, _)| f == m.file))
                        .min_by_key(|m| !m.recommended)
                        .map(|m| m.file.to_string())
                })
                .or_else(|| installed.first().map(|(f, _)| f.clone()))
                .ok_or(AiError::Engine(EngineError::NoModel))?;
            let log = self.engine_log();
            cfg.engine = Some(EngineConfig::new(server, self.models_dir.join(chosen), log));
            Ok(cfg)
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
            let result = match self.resolve(&settings) {
                Ok(cfg) => self.controller.enable(cfg).await.map_err(CmdError::from),
                Err(e) => Err(e),
            };
            match result {
                Ok(info) => {
                    settings.enabled = true;
                    self.set_runtime(Some(info.models), None);
                    self.store(path, settings).await
                }
                Err(e) => {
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
            if let AiError::Engine(e) = e {
                return e.into();
            }
            let code = match &e {
                AiError::Disabled => "aiDisabled",
                AiError::NonLocalEndpoint(_) => "aiNonLocal",
                AiError::InvalidUrl(_) => "aiBadUrl",
                AiError::Http(_) => "aiUnavailable",
                AiError::BadResponse(_) => "aiBadResponse",
                AiError::NoModels => "aiNoModels",
                AiError::Engine(_) => unreachable!(),
            };
            CmdError::new(code, e.to_string())
        }
    }

    impl From<EngineError> for CmdError {
        fn from(e: EngineError) -> Self {
            let code = match &e {
                EngineError::NoServer => "aiNoEngine",
                EngineError::NoModel => "aiNoModel",
                EngineError::Spawn(_) | EngineError::Exited { .. } => "aiEngineFailed",
                EngineError::Timeout { .. } => "aiEngineTimeout",
                EngineError::Cancelled => "aiDownloadCancelled",
                EngineError::Corrupt => "aiDownloadCorrupt",
                EngineError::Http(_) => "aiDownloadNetwork",
                EngineError::Io(_) => "aiDisk",
            };
            CmdError::new(code, e.to_string())
        }
    }

    /// Busca el motor incluido en los recursos de la app (o junto al ejecutable, en modo
    /// portable y en desarrollo). Solo mira el disco: no arranca nada.
    pub fn init_engine(app: &tauri::AppHandle) {
        let mut roots = Vec::new();
        if let Ok(dir) = app.path().resource_dir() {
            roots.push(dir);
        }
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
        {
            roots.push(dir);
        }
        // `cargo tauri dev`: el motor descargado por fetch-engine.mjs en src-tauri/engine.
        if cfg!(debug_assertions) {
            roots.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        }
        let server = engine::find_server(&roots);
        tracing::info!(?server, "motor de IA integrado");
        let state = app.state::<AppState>();
        // Un motor que quedó en marcha tras un cierre forzado de TermX.
        engine::reap_stale(&state.ai.engine_log());
        let _ = state.ai.server.set(server);
    }

    /// Al cerrar la app: mata el motor integrado si está en marcha. El ajuste guardado no
    /// cambia (si estaba encendida, vuelve a encenderse al abrir).
    pub fn shutdown(app: &tauri::AppHandle) {
        let ai = app.state::<AppState>().ai.controller.clone();
        if ai.is_enabled() {
            tauri::async_runtime::block_on(ai.disable());
        }
    }

    /// Al arrancar: si el usuario la dejó encendida, se vuelve a encender en segundo plano.
    /// Apagada no se hace nada (ni siquiera se sondea el proveedor).
    pub fn restore(app: &tauri::AppHandle) {
        use tauri::Manager;
        let state = app.state::<AppState>();
        let settings = state.ai.settings();
        // Sin licencia que incluya el copiloto, no se enciende al arrancar (queda apagada).
        if !settings.enabled || state.require_ai(termx_license::Feature::AiExplain).is_err() {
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
        state.require_ai(termx_license::Feature::AiExplain)?;
        state.ai.enable(&state.paths.ai(), settings).await?;
        Ok(state.ai.status())
    }

    #[tauri::command]
    pub async fn ai_disable(state: State<'_, AppState>) -> Result<AiStatus, CmdError> {
        state.ai.disable(&state.paths.ai()).await?;
        Ok(state.ai.status())
    }

    #[tauri::command]
    pub fn ai_engine(state: State<'_, AppState>) -> EngineInfo {
        state.ai.engine_info()
    }

    /// Descarga un modelo del catálogo en segundo plano. El progreso llega por el evento
    /// `ai-download`. Es lo único de la IA que sale a Internet, y solo al pulsar «Descargar».
    #[tauri::command]
    pub fn ai_model_download(
        app: tauri::AppHandle,
        state: State<'_, AppState>,
        id: String,
    ) -> Result<(), CmdError> {
        crate::edition::require(crate::edition::Capability::Ai)?;
        state.require_ai(termx_license::Feature::AiExplain)?;
        let model = engine::catalog::find(&id)
            .ok_or_else(|| CmdError::new("invalid", "modelo desconocido"))?;
        let cancel = CancelFlag::default();
        {
            let mut slot = state
                .ai
                .download
                .lock()
                .map_err(|_| CmdError::internal("lock"))?;
            if matches!(&*slot, Some((p, _)) if p.state == "running") {
                return Err(CmdError::new("busy", "ya hay una descarga en curso"));
            }
            *slot = Some((
                DownloadProgress {
                    id: id.clone(),
                    done: 0,
                    total: model.size,
                    state: "running",
                    error: None,
                },
                cancel.clone(),
            ));
        }
        let dest = state.ai.models_dir.join(model.file);
        #[allow(unused_mut)]
        let mut url = model.url.to_string();
        // Solo en desarrollo/E2E: servir el modelo desde un servidor local.
        #[cfg(debug_assertions)]
        if let Ok(base) = std::env::var("TERMX_AI_DOWNLOAD_BASE") {
            url = url.replace("https://huggingface.co", base.trim_end_matches('/'));
        }
        tauri::async_runtime::spawn(async move {
            let spec = engine::DownloadSpec {
                url,
                sha256: model.sha256.into(),
                size: model.size,
            };
            let publish = |p: DownloadProgress| {
                let state = app.state::<AppState>();
                if let Ok(mut slot) = state.ai.download.lock()
                    && let Some((cur, _)) = slot.as_mut()
                {
                    *cur = p.clone();
                }
                let _ = app.emit("ai-download", p);
            };
            let result = engine::download::download(&spec, &dest, &cancel, |done, total| {
                publish(DownloadProgress {
                    id: model.id.into(),
                    done,
                    total,
                    state: "running",
                    error: None,
                })
            })
            .await;
            let (state, error) = match result {
                Ok(()) => ("done", None),
                Err(EngineError::Cancelled) => ("cancelled", None),
                Err(e) => {
                    tracing::warn!(error = %e, "descarga de modelo fallida");
                    ("error", Some(CmdError::from(e)))
                }
            };
            let total = model.size;
            let done = if state == "done" { total } else { 0 };
            publish(DownloadProgress {
                id: model.id.into(),
                done,
                total,
                state,
                error,
            });
        });
        Ok(())
    }

    #[tauri::command]
    pub fn ai_model_cancel(state: State<'_, AppState>) {
        if let Ok(slot) = state.ai.download.lock()
            && let Some((_, cancel)) = slot.as_ref()
        {
            cancel.cancel();
        }
    }

    /// Borra un modelo descargado (y su descarga a medias). Si es el que está en uso,
    /// apaga antes la IA para que el motor suelte el archivo.
    #[tauri::command]
    pub async fn ai_model_delete(
        state: State<'_, AppState>,
        file: String,
    ) -> Result<EngineInfo, CmdError> {
        if !engine::valid_model_file(&file) {
            return Err(CmdError::new("invalid", "nombre de modelo no válido"));
        }
        let stem = file.trim_end_matches(".gguf").to_string();
        if state.ai.controller.is_enabled()
            && state.ai.settings().provider == ProviderKind::Builtin
            && state.ai.controller.active_model().as_deref() == Some(stem.as_str())
        {
            state.ai.disable(&state.paths.ai()).await?;
        }
        let path = state.ai.models_dir.join(&file);
        blocking(move || {
            let _ = std::fs::remove_file(engine::download::partial_path(&path));
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        })
        .await??;
        Ok(state.ai.engine_info())
    }

    /// Copia un `.gguf` elegido por el usuario a la carpeta de modelos (redes sin Internet).
    #[tauri::command]
    pub async fn ai_model_import(
        state: State<'_, AppState>,
        path: String,
    ) -> Result<EngineInfo, CmdError> {
        let src = PathBuf::from(&path);
        let file = src
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !engine::valid_model_file(&file) {
            return Err(CmdError::new(
                "aiNotGguf",
                "el archivo no es un modelo .gguf",
            ));
        }
        let dir = state.ai.models_dir.clone();
        blocking(move || -> Result<(), CmdError> {
            use std::io::Read;
            let mut magic = [0u8; 4];
            std::fs::File::open(&src)?.read_exact(&mut magic)?;
            if &magic != b"GGUF" {
                return Err(CmdError::new(
                    "aiNotGguf",
                    "el archivo no es un modelo .gguf",
                ));
            }
            std::fs::create_dir_all(&dir)?;
            let dest = dir.join(&file);
            let tmp = engine::download::partial_path(&dest);
            std::fs::copy(&src, &tmp)?;
            std::fs::rename(tmp, dest)?;
            Ok(())
        })
        .await??;
        Ok(state.ai.engine_info())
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
        // Explicar errores es Free; pedir comandos en lenguaje natural es Pro.
        state.require_ai(match task {
            CopilotTask::ExplainError => termx_license::Feature::AiExplain,
            CopilotTask::Translate { .. } => termx_license::Feature::AiCopilot,
        })?;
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
        let st = AiState::load(&path, dir.join("models"));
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
        assert_eq!(
            AiSettings::default().provider,
            termx_ai::ProviderKind::Builtin,
            "por defecto, el motor integrado"
        );
        saved.save(&path).unwrap();
        let st = AiState::load(&path, dir.join("models"));
        assert_eq!(st.settings(), saved);
        assert!(st.status().starting);
        assert!(
            !st.status().enabled,
            "encender es asíncrono: aún no hay adaptador"
        );
        assert_eq!(saved.config().context_lines, 200);

        // Un archivo dañado no enciende nada.
        std::fs::write(&path, b"{no es json").unwrap();
        assert!(!AiState::load(&path, dir.join("models")).settings().enabled);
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
    pub fn init_engine(_app: &tauri::AppHandle) {}
    pub fn shutdown(_app: &tauri::AppHandle) {}

    #[tauri::command]
    pub fn ai_engine() -> Option<()> {
        None
    }

    #[tauri::command]
    pub fn ai_model_download(id: String) -> Result<(), CmdError> {
        let _ = id;
        Err(not_built())
    }

    #[tauri::command]
    pub fn ai_model_cancel() {}

    #[tauri::command]
    pub async fn ai_model_delete(file: String) -> Result<(), CmdError> {
        let _ = file;
        Err(not_built())
    }

    #[tauri::command]
    pub async fn ai_model_import(path: String) -> Result<(), CmdError> {
        let _ = path;
        Err(not_built())
    }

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
