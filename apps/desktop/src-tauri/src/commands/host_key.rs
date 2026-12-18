//! Diálogo de llave de host: el verificador TOFU pregunta a la UI y espera la respuesta.
//!
//! ```text
//! russh check_server_key ─► TofuVerifier ─► UiPrompt::ask ─emit "host-key-prompt"─► diálogo
//!                                                ▲                                      │
//!                                                └──── oneshot ◄── answer_host_key ◄────┘
//! ```

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use termx_ssh::known_hosts::{HostKeyDecision, HostKeyPrompt, HostKeyQuestion};

use crate::state::{AppState, HostKeyPrompts};

/// Sin respuesta en este tiempo, se rechaza (el servidor cortaría igualmente).
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyPromptEvent {
    pub prompt_id: u32,
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub previous_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Reject,
    AcceptOnce,
    AcceptAndSave,
}

impl From<Decision> for HostKeyDecision {
    fn from(d: Decision) -> Self {
        match d {
            Decision::Reject => HostKeyDecision::Reject,
            Decision::AcceptOnce => HostKeyDecision::AcceptOnce,
            Decision::AcceptAndSave => HostKeyDecision::AcceptAndSave,
        }
    }
}

pub struct UiPrompt {
    pub app: AppHandle,
    pub prompts: HostKeyPrompts,
}

#[async_trait::async_trait]
impl HostKeyPrompt for UiPrompt {
    async fn ask(&self, q: HostKeyQuestion) -> HostKeyDecision {
        let (prompt_id, rx) = self.prompts.register();
        let event = HostKeyPromptEvent {
            prompt_id,
            host: q.host,
            port: q.port,
            algorithm: q.algorithm,
            fingerprint: q.fingerprint,
            previous_fingerprint: q.previous_fingerprint,
        };
        if self.app.emit("host-key-prompt", event).is_err() {
            self.prompts.discard(prompt_id);
            return HostKeyDecision::Reject;
        }
        match tokio::time::timeout(ANSWER_TIMEOUT, rx).await {
            Ok(Ok(decision)) => decision,
            _ => {
                self.prompts.discard(prompt_id);
                HostKeyDecision::Reject
            }
        }
    }
}

#[tauri::command]
pub fn answer_host_key(state: State<'_, AppState>, prompt_id: u32, decision: Decision) -> bool {
    state.host_key_prompts.answer(prompt_id, decision.into())
}
