//! Preguntas durante la autenticación: código de doble factor, contraseña que pide el
//! servidor, PIN de la llave física y aviso de que hay que tocarla. Mismo camino que
//! [`super::host_key`]: evento a la UI y respuesta por `answer_auth`.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use termx_ssh::{AgentKey, AuthInteraction, AuthQuestion, QuestionKind};

use super::error::CmdError;
use crate::state::{AppState, AuthPrompts};

/// OpenSSH corta a los dos minutos de abrir la conexión sin autenticarse.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FieldEvent {
    prompt: String,
    echo: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthPromptEvent {
    prompt_id: u32,
    /// `server` | `password` | `pin`
    kind: &'static str,
    user: String,
    host: String,
    port: u16,
    title: String,
    instructions: String,
    fields: Vec<FieldEvent>,
    retry: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TouchEvent {
    host: String,
    waiting: bool,
}

pub struct UiAuth {
    pub app: AppHandle,
    pub prompts: AuthPrompts,
}

#[async_trait::async_trait]
impl AuthInteraction for UiAuth {
    async fn ask(&self, q: AuthQuestion) -> Option<Vec<String>> {
        let (prompt_id, rx) = self.prompts.register();
        let event = AuthPromptEvent {
            prompt_id,
            kind: match q.kind {
                QuestionKind::Server => "server",
                QuestionKind::Password => "password",
                QuestionKind::SecurityKeyPin => "pin",
            },
            user: q.user,
            host: q.host,
            port: q.port,
            title: q.title,
            instructions: q.instructions,
            fields: q
                .fields
                .into_iter()
                .map(|f| FieldEvent {
                    prompt: f.prompt,
                    echo: f.echo,
                })
                .collect(),
            retry: q.retry,
        };
        if self.app.emit("auth-prompt", event).is_err() {
            self.prompts.discard(prompt_id);
            return None;
        }
        match tokio::time::timeout(ANSWER_TIMEOUT, rx).await {
            Ok(answer) => answer.ok().flatten(),
            Err(_) => {
                self.prompts.discard(prompt_id);
                // La pregunta ya no sirve: que la UI quite el diálogo.
                let _ = self.app.emit("auth-prompt-expired", prompt_id);
                None
            }
        }
    }

    fn touch(&self, host: &str, waiting: bool) {
        let event = TouchEvent {
            host: host.into(),
            waiting,
        };
        let _ = self.app.emit("security-key-touch", event);
    }
}

/// `answers: null` = cancelar.
#[tauri::command]
pub fn answer_auth(
    state: State<'_, AppState>,
    prompt_id: u32,
    answers: Option<Vec<String>>,
) -> bool {
    state.auth_prompts.answer(prompt_id, answers)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentKeyInfo {
    algorithm: String,
    fingerprint: String,
    comment: String,
    certificate: bool,
}

impl From<AgentKey> for AgentKeyInfo {
    fn from(k: AgentKey) -> Self {
        Self {
            algorithm: k.algorithm,
            fingerprint: k.fingerprint,
            comment: k.comment,
            certificate: k.certificate,
        }
    }
}

/// Llaves cargadas en el agente SSH, para elegir una en el editor.
#[tauri::command]
pub async fn agent_keys(socket: Option<String>) -> Result<Vec<AgentKeyInfo>, CmdError> {
    let socket = super::session::agent_socket(socket);
    let keys = tokio::time::timeout(
        Duration::from_secs(10),
        termx_ssh::agent_keys(socket.as_deref()),
    )
    .await
    .map_err(|_| CmdError::new("agentUnavailable", "el agente SSH no responde"))??;
    Ok(keys.into_iter().map(Into::into).collect())
}
