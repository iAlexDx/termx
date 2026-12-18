use std::sync::{Arc, RwLock};

use crate::adapter::{AiAdapter, AiError, ProviderInfo, ProviderKind};
use crate::context::{CopilotTask, DeviceContext, Suggestion};
use crate::providers::{OllamaAdapter, OpenAiCompatAdapter};
use crate::sanitize::{RedactingSanitizer, Sanitizer};

/// Configuración elegida por el usuario en Ajustes → IA.
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub provider: ProviderKind,
    pub base_url: String,
    /// `None` = usar el primer modelo instalado.
    pub model: Option<String>,
    /// Líneas de consola que se envían como contexto.
    pub context_lines: usize,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: ProviderKind::Ollama,
            base_url: crate::providers::OLLAMA_DEFAULT_URL.to_string(),
            model: None,
            context_lines: 40,
        }
    }
}

enum State {
    /// Sin adaptador, sin cliente HTTP, sin tareas: coste cero.
    Disabled,
    Enabled {
        adapter: Arc<dyn AiAdapter>,
        model: String,
        context_lines: usize,
    },
}

/// Interruptor maestro del módulo de IA. Clonable y barato de consultar desde cualquier tarea.
#[derive(Clone)]
pub struct AiController {
    state: Arc<RwLock<State>>,
    sanitizer: Arc<dyn Sanitizer>,
}

impl Default for AiController {
    fn default() -> Self {
        Self {
            state: Arc::new(RwLock::new(State::Disabled)),
            sanitizer: Arc::new(RedactingSanitizer),
        }
    }
}

impl AiController {
    pub fn is_enabled(&self) -> bool {
        matches!(*self.state.read().expect("lock IA"), State::Enabled { .. })
    }

    /// Enciende la IA: valida que el endpoint sea local, detecta modelos y crea el adaptador.
    pub async fn enable(&self, cfg: AiConfig) -> Result<ProviderInfo, AiError> {
        // 1) Sondeo con un modelo provisional para listar los instalados.
        let probe = build_adapter(&cfg, String::new())?;
        let info = probe.probe().await?;
        let model = match cfg.model.clone() {
            Some(m) => m,
            None => info.models.first().cloned().ok_or(AiError::NoModels)?,
        };
        // 2) Adaptador definitivo.
        let adapter = build_adapter(&cfg, model.clone())?;
        *self.state.write().expect("lock IA") = State::Enabled {
            adapter,
            model,
            context_lines: cfg.context_lines,
        };
        Ok(info)
    }

    /// Apaga la IA: suelta el adaptador (y su pool HTTP) y pide al proveedor liberar el modelo.
    pub async fn disable(&self) {
        let previous =
            std::mem::replace(&mut *self.state.write().expect("lock IA"), State::Disabled);
        if let State::Enabled { adapter, .. } = previous {
            adapter.release().await;
        }
    }

    pub fn active_model(&self) -> Option<String> {
        match &*self.state.read().expect("lock IA") {
            State::Enabled { model, .. } => Some(model.clone()),
            State::Disabled => None,
        }
    }

    pub fn context_lines(&self) -> usize {
        match &*self.state.read().expect("lock IA") {
            State::Enabled { context_lines, .. } => *context_lines,
            State::Disabled => 0,
        }
    }

    /// Sanitiza el contexto y pide una sugerencia. Nunca ejecuta nada.
    pub async fn suggest(
        &self,
        mut ctx: DeviceContext,
        task: CopilotTask,
    ) -> Result<Suggestion, AiError> {
        let adapter = match &*self.state.read().expect("lock IA") {
            State::Enabled { adapter, .. } => adapter.clone(),
            State::Disabled => return Err(AiError::Disabled),
        };
        for line in &mut ctx.recent_output {
            if let std::borrow::Cow::Owned(clean) = self.sanitizer.sanitize(line) {
                *line = clean;
            }
        }
        let task = match task {
            CopilotTask::Translate { request } => CopilotTask::Translate {
                request: self.sanitizer.sanitize(&request).into_owned(),
            },
            other => other,
        };
        adapter.suggest(&ctx, &task).await
    }
}

fn build_adapter(cfg: &AiConfig, model: String) -> Result<Arc<dyn AiAdapter>, AiError> {
    Ok(match cfg.provider {
        ProviderKind::Ollama => Arc::new(OllamaAdapter::new(&cfg.base_url, model)?),
        kind @ (ProviderKind::LmStudio | ProviderKind::LlamaCpp) => {
            Arc::new(OpenAiCompatAdapter::new(kind, &cfg.base_url, model)?)
        }
    })
}

/// Sondea en paralelo los puertos por defecto de Ollama, LM Studio y llama.cpp.
/// Pensado para el asistente de primera configuración; tarda como máximo ~2 s.
/// Solo se llama cuando el usuario lo pide (Ajustes → IA → Detectar).
pub async fn detect_local_providers() -> Vec<ProviderInfo> {
    use crate::providers::{LLAMA_CPP_DEFAULT_URL, LM_STUDIO_DEFAULT_URL, OLLAMA_DEFAULT_URL};
    detect_providers_at(&[
        (ProviderKind::Ollama, OLLAMA_DEFAULT_URL),
        (ProviderKind::LmStudio, LM_STUDIO_DEFAULT_URL),
        (ProviderKind::LlamaCpp, LLAMA_CPP_DEFAULT_URL),
    ])
    .await
}

/// Como [`detect_local_providers`], con direcciones propias (solo loopback; el resto se ignora).
pub async fn detect_providers_at(candidates: &[(ProviderKind, &str)]) -> Vec<ProviderInfo> {
    let probes = candidates.iter().map(|&(provider, url)| {
        let url = url.to_string();
        async move {
            let cfg = AiConfig {
                provider,
                base_url: url,
                ..AiConfig::default()
            };
            build_adapter(&cfg, String::new()).ok()?.probe().await.ok()
        }
    });
    let mut found = Vec::new();
    for p in probes.map(tokio::spawn).collect::<Vec<_>>() {
        if let Ok(Some(info)) = p.await {
            found.push(info);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_by_default_and_rejects_requests() {
        let ai = AiController::default();
        assert!(!ai.is_enabled());
        let err = ai
            .suggest(DeviceContext::default(), CopilotTask::ExplainError)
            .await
            .unwrap_err();
        assert!(matches!(err, AiError::Disabled));
    }

    #[tokio::test]
    async fn refuses_remote_endpoints() {
        let ai = AiController::default();
        let cfg = AiConfig {
            base_url: "http://10.0.0.5:11434".into(),
            ..AiConfig::default()
        };
        assert!(matches!(
            ai.enable(cfg).await,
            Err(AiError::NonLocalEndpoint(_))
        ));
        assert!(!ai.is_enabled());
    }
}
