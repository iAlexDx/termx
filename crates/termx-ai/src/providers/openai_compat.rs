use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::{ensure_local, http_client};
use crate::adapter::{AiAdapter, AiError, ProviderInfo, ProviderKind};
use crate::context::{CopilotTask, DeviceContext, Suggestion, parse_model_output};

pub const LM_STUDIO_DEFAULT_URL: &str = "http://localhost:1234";
pub const LLAMA_CPP_DEFAULT_URL: &str = "http://localhost:8080";

/// Adaptador para servidores locales con API compatible OpenAI
/// (`/v1/models`, `/v1/chat/completions`): LM Studio y llama.cpp `llama-server`.
pub struct OpenAiCompatAdapter {
    kind: ProviderKind,
    base: Url,
    model: String,
    http: reqwest::Client,
}

impl OpenAiCompatAdapter {
    pub fn new(
        kind: ProviderKind,
        base_url: &str,
        model: impl Into<String>,
    ) -> Result<Self, AiError> {
        Ok(Self {
            kind,
            base: ensure_local(base_url)?,
            model: model.into(),
            http: http_client(Duration::from_secs(120)),
        })
    }
}

#[async_trait]
impl AiAdapter for OpenAiCompatAdapter {
    fn kind(&self) -> ProviderKind {
        self.kind
    }

    async fn probe(&self) -> Result<ProviderInfo, AiError> {
        #[derive(Deserialize)]
        struct Models {
            data: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Model {
            id: String,
        }
        let models: Models = self
            .http
            .get(self.base.join("v1/models")?)
            .timeout(Duration::from_secs(2))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(ProviderInfo {
            kind: self.kind,
            base_url: self.base.to_string(),
            models: models.data.into_iter().map(|m| m.id).collect(),
        })
    }

    async fn suggest(
        &self,
        ctx: &DeviceContext,
        task: &CopilotTask,
    ) -> Result<Suggestion, AiError> {
        #[derive(Deserialize)]
        struct Resp {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Msg,
        }
        #[derive(Deserialize)]
        struct Msg {
            content: String,
        }
        let body = json!({
            "model": self.model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": ctx.system_prompt() },
                { "role": "user", "content": ctx.user_prompt(task) },
            ],
        });
        let resp = self
            .http
            .post(self.base.join("v1/chat/completions")?)
            .json(&body)
            .send()
            .await?;
        // Un 4xx/5xx de llama-server explica el motivo (p. ej. contexto demasiado largo).
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::BadResponse(format!(
                "HTTP {status}: {}",
                text.chars().take(300).collect::<String>()
            )));
        }
        let resp: Resp = resp.json().await?;
        let content = resp
            .choices
            .into_iter()
            .next()
            .map(|c| c.message.content)
            .unwrap_or_default();
        let (commands, explanation) = parse_model_output(&content).map_err(AiError::BadResponse)?;
        Ok(Suggestion::from_model(commands, explanation))
    }
}
