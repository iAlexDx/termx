//! Comandos IPC de sesión. Capa fina: traduce peticiones de la UI a `termx-session`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use termx_session::{SessionEvent, SessionOptions, SessionSink};
use termx_ssh::{SshAuth, SshConfig};

use crate::state::{AppState, SessionId};

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AuthRequest {
    Password {
        password: String,
    },
    Key {
        path: String,
        passphrase: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthRequest,
    #[serde(default)]
    pub legacy: bool,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedSession {
    pub id: SessionId,
    pub banner: String,
    pub host_fingerprint: Option<String>,
}

/// Lleva la salida a la UI: bytes crudos (ArrayBuffer en JS) y eventos en JSON.
struct ChannelSink {
    data: Channel<InvokeResponseBody>,
    events: Channel<SessionEvent>,
}

impl SessionSink for ChannelSink {
    fn data(&mut self, batch: Vec<u8>) {
        let _ = self.data.send(InvokeResponseBody::Raw(batch));
    }

    fn event(&mut self, event: SessionEvent) {
        let _ = self.events.send(event);
    }
}

impl ConnectRequest {
    fn into_config(self) -> (SshConfig, SessionOptions) {
        let auth = match self.auth {
            AuthRequest::Password { password } => SshAuth::Password(password),
            AuthRequest::Key { path, passphrase } => SshAuth::PrivateKey {
                path: expand_home(&path),
                passphrase: passphrase.filter(|p| !p.is_empty()),
            },
        };
        let mut cfg = SshConfig::new(self.host, self.port, self.user, auth);
        cfg.legacy_algorithms = self.legacy;
        let opts = SessionOptions {
            cols: self.cols.max(1),
            rows: self.rows.max(1),
            manual_hint: None,
        };
        (cfg, opts)
    }
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|home| PathBuf::from(home).join(rest))
            .unwrap_or_else(|| PathBuf::from(path)),
        None => PathBuf::from(path),
    }
}

#[tauri::command]
pub async fn open_session(
    state: State<'_, AppState>,
    request: ConnectRequest,
    on_data: Channel<InvokeResponseBody>,
    on_event: Channel<SessionEvent>,
) -> Result<OpenedSession, String> {
    let (cfg, opts) = request.into_config();
    let sink = ChannelSink {
        data: on_data,
        events: on_event,
    };
    let session = termx_session::open(&cfg, opts, sink)
        .await
        .map_err(|e| e.to_string())?;
    let banner = session.info.banner.clone();
    let host_fingerprint = session.info.host_fingerprint.clone();
    let id = state.insert(session);
    Ok(OpenedSession {
        id,
        banner,
        host_fingerprint,
    })
}

#[tauri::command]
pub async fn write_session(
    state: State<'_, AppState>,
    id: SessionId,
    data: String,
) -> Result<(), String> {
    let session = state.get(id).ok_or("sesión no encontrada")?;
    session
        .write(data.into_bytes())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resize_session(
    state: State<'_, AppState>,
    id: SessionId,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    let session = state.get(id).ok_or("sesión no encontrada")?;
    session
        .resize(cols.max(1), rows.max(1))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn close_session(state: State<'_, AppState>, id: SessionId) -> Result<(), String> {
    if let Some(session) = state.remove(id) {
        session.close().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ui_requests() {
        let req: ConnectRequest = serde_json::from_str(
            r#"{"host":"10.0.0.1","port":22,"user":"admin",
                "auth":{"kind":"key","path":"~/.ssh/id_ed25519","passphrase":""},
                "cols":120,"rows":32}"#,
        )
        .unwrap();
        let (cfg, opts) = req.into_config();
        assert!(!cfg.legacy_algorithms);
        assert_eq!((opts.cols, opts.rows), (120, 32));
        match cfg.auth {
            SshAuth::PrivateKey { path, passphrase } => {
                assert!(path.ends_with(".ssh/id_ed25519"));
                assert!(passphrase.is_none(), "passphrase vacía = sin passphrase");
            }
            other => panic!("auth inesperada: {other:?}"),
        }
    }

    #[test]
    fn expand_home_leaves_absolute_paths() {
        assert_eq!(expand_home("/etc/key"), PathBuf::from("/etc/key"));
    }
}
