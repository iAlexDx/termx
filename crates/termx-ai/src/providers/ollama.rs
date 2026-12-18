use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::{ensure_local, http_client};
use crate::adapter::{AiAdapter, AiError, ProviderInfo, ProviderKind};
use crate::context::{CopilotTask, DeviceContext, Suggestion, parse_model_output};
use crate::safety::assess_risk;

pub const OLLAMA_DEFAULT_URL: &str = "http://localhost:11434";

/// Adaptador para la API nativa de Ollama (`/api/tags`, `/api/chat`).
pub struct OllamaAdapter {
    base: Url,
    model: String,
    http: reqwest::Client,
}

impl OllamaAdapter {
    pub fn new(base_url: &str, model: impl Into<String>) -> Result<Self, AiError> {
        Ok(Self {
            base: ensure_local(base_url)?,
            model: model.into(),
            http: http_client(Duration::from_secs(120)),
        })
    }
}

#[async_trait]
impl AiAdapter for OllamaAdapter {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Ollama
    }

    async fn probe(&self) -> Result<ProviderInfo, AiError> {
        #[derive(Deserialize)]
        struct Tags {
            models: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Model {
            name: String,
        }
        let tags: Tags = self
            .http
            .get(self.base.join("api/tags")?)
            .timeout(Duration::from_secs(2))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(ProviderInfo {
            kind: ProviderKind::Ollama,
            base_url: self.base.to_string(),
            models: tags.models.into_iter().map(|m| m.name).collect(),
        })
    }

    async fn suggest(
        &self,
        ctx: &DeviceContext,
        task: &CopilotTask,
    ) -> Result<Suggestion, AiError> {
        #[derive(Deserialize)]
        struct ChatResponse {
            message: Message,
        }
        #[derive(Deserialize)]
        struct Message {
            content: String,
        }
        let body = json!({
            "model": self.model,
            "stream": false,
            "format": "json",
            "keep_alive": "5m",
            "options": { "temperature": 0.1 },
            "messages": [
                { "role": "system", "content": ctx.system_prompt() },
                { "role": "user", "content": ctx.user_prompt(task) },
            ],
        });
        let resp: ChatResponse = self
            .http
            .post(self.base.join("api/chat")?)
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let (commands, explanation) =
            parse_model_output(&resp.message.content).map_err(AiError::BadResponse)?;
        Ok(Suggestion {
            risk: assess_risk(&commands),
            commands,
            explanation,
        })
    }

    /// Al apagar el interruptor pedimos a Ollama que descargue el modelo de RAM/VRAM.
    async fn release(&self) {
        let body = json!({ "model": self.model, "keep_alive": 0 });
        if let Ok(url) = self.base.join("api/generate") {
            let _ = self
                .http
                .post(url)
                .timeout(Duration::from_secs(2))
                .json(&body)
                .send()
                .await;
        }
    }
}
