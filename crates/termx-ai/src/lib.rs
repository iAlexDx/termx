//! # termx-ai
//!
//! Módulo de IA **opcional, local y desacoplado** de TermX.
//!
//! * [`AiController`] es el interruptor maestro. Deshabilitado no guarda ningún
//!   adaptador, cliente HTTP ni tarea: coste cero en RAM/CPU.
//! * [`AiAdapter`] es el puerto (patrón adaptador). Implementaciones incluidas:
//!   [`providers::OllamaAdapter`] y [`providers::OpenAiCompatAdapter`] (LM Studio, llama.cpp).
//! * [`engine`]: motor integrado (`llama-server` incluido en el instalador) y descarga de
//!   modelos, para no tener que instalar Ollama ni LM Studio aparte.
//! * [`DeviceContext`] es el único dato que entra: lo construye la app a partir del motor
//!   de fingerprinting. Este crate no sabe nada de SSH.
//! * Las sugerencias se devuelven como texto para **insertar**; no existe ninguna ruta
//!   que las ejecute.

mod adapter;
mod context;
mod controller;
pub mod engine;
pub mod providers;
mod safety;
mod sanitize;

pub use adapter::{AiAdapter, AiError, ProviderInfo, ProviderKind};
pub use context::{CopilotTask, DeviceContext, Language, Suggestion, insertable_line};
pub use controller::{AiConfig, AiController, detect_local_providers, detect_providers_at};
pub use safety::{Risk, assess_risk};
pub use sanitize::{RedactingSanitizer, Sanitizer};
