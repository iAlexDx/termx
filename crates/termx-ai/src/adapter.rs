use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::context::{CopilotTask, DeviceContext, Suggestion};

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("el módulo de IA está deshabilitado")]
    Disabled,
    #[error("endpoint no permitido: {0} (solo se aceptan direcciones locales)")]
    NonLocalEndpoint(String),
    #[error("URL inválida: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("proveedor no disponible: {0}")]
    Http(#[from] reqwest::Error),
    #[error("respuesta del modelo no válida: {0}")]
    BadResponse(String),
    #[error("no hay modelos instalados en el proveedor")]
    NoModels,
    #[error(transparent)]
    Engine(#[from] crate::engine::EngineError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// Motor integrado: `llama-server` incluido en TermX y gestionado por la app.
    Builtin,
    Ollama,
    LmStudio,
    LlamaCpp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub kind: ProviderKind,
    pub base_url: String,
    pub models: Vec<String>,
}

/// Puerto de salida hacia un motor LLM. Añadir un proveedor = implementar este trait.
#[async_trait]
pub trait AiAdapter: Send + Sync {
    fn kind(&self) -> ProviderKind;

    /// Comprueba disponibilidad y lista modelos instalados.
    async fn probe(&self) -> Result<ProviderInfo, AiError>;

    /// Genera una sugerencia a partir del contexto (ya sanitizado).
    async fn suggest(&self, ctx: &DeviceContext, task: &CopilotTask)
    -> Result<Suggestion, AiError>;

    /// Libera recursos del proveedor al apagar el interruptor (p. ej. descargar el modelo).
    async fn release(&self) {}
}
