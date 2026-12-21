//! Túneles SSH de una sesión abierta: los del perfil se abren al conectar y la UI
//! puede añadir o quitar otros sobre la marcha.

use serde::Serialize;
use tauri::State;
use termx_profiles::{TunnelKind, TunnelSpec};
use termx_ssh::forward::{Forward, ForwardSpec};

use super::error::CmdError;
use super::session::session;
use crate::state::{AppState, LiveSession, SessionId};

/// Túnel abierto, como lo ve la UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelInfo {
    pub id: u32,
    pub kind: TunnelKind,
    pub bind_addr: String,
    /// Puerto real (si se pidió 0, el que asignó el SO o el servidor).
    pub bind_port: u16,
    pub dest_host: String,
    pub dest_port: u16,
    pub from_profile: bool,
    pub active: usize,
    pub total: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

pub fn to_forward(t: &TunnelSpec) -> ForwardSpec {
    let bind_addr = if t.bind_addr.trim().is_empty() {
        "127.0.0.1".to_string()
    } else {
        t.bind_addr.trim().to_string()
    };
    match t.kind {
        TunnelKind::Local => ForwardSpec::Local {
            bind_addr,
            bind_port: t.bind_port,
            dest_host: t.dest_host.trim().to_string(),
            dest_port: t.dest_port,
        },
        TunnelKind::Remote => ForwardSpec::Remote {
            bind_addr,
            bind_port: t.bind_port,
            dest_host: t.dest_host.trim().to_string(),
            dest_port: t.dest_port,
        },
        TunnelKind::Dynamic => ForwardSpec::Dynamic {
            bind_addr,
            bind_port: t.bind_port,
        },
    }
}

fn info(id: u32, from_profile: bool, f: &Forward) -> TunnelInfo {
    let c = f.counters();
    let (kind, bind_addr, dest_host, dest_port) = match &f.spec {
        ForwardSpec::Local {
            bind_addr,
            dest_host,
            dest_port,
            ..
        } => (TunnelKind::Local, bind_addr, dest_host.clone(), *dest_port),
        ForwardSpec::Remote {
            bind_addr,
            dest_host,
            dest_port,
            ..
        } => (TunnelKind::Remote, bind_addr, dest_host.clone(), *dest_port),
        ForwardSpec::Dynamic { bind_addr, .. } => {
            (TunnelKind::Dynamic, bind_addr, String::new(), 0)
        }
    };
    TunnelInfo {
        id,
        kind,
        bind_addr: bind_addr.clone(),
        bind_port: f.bound_port,
        dest_host,
        dest_port,
        from_profile,
        active: c.active,
        total: c.total,
        bytes_in: c.bytes_in,
        bytes_out: c.bytes_out,
    }
}

fn list(live: &LiveSession) -> Vec<TunnelInfo> {
    live.tunnels
        .lock()
        .map(|t| {
            t.iter()
                .map(|x| info(x.id, x.from_profile, &x.forward))
                .collect()
        })
        .unwrap_or_default()
}

/// Túnel del perfil que no se pudo abrir; la UI traduce `error`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelError {
    /// `L 127.0.0.1:8080 → 10.0.0.5:80`
    pub tunnel: String,
    pub error: CmdError,
}

/// Abre los túneles del perfil. Los que fallan (puerto ocupado, servidor que no
/// permite reenvío) se informan sin cortar la sesión.
pub async fn open_profile_tunnels(
    state: &AppState,
    live: &LiveSession,
    specs: Vec<TunnelSpec>,
) -> (Vec<TunnelInfo>, Vec<TunnelError>) {
    let mut errors = Vec::new();
    if let Some(conn) = live.ssh() {
        for t in specs {
            let spec = to_forward(&t);
            // Esta sesión aún no está en el estado: sus túneles se suman aparte.
            let allowed = crate::edition::require(crate::edition::Capability::Tunnels)
                .and_then(|()| state.check_tunnels(live.tunnel_count() + 1));
            if let Err(error) = allowed {
                errors.push(TunnelError {
                    tunnel: spec.describe(),
                    error,
                });
                continue;
            }
            match conn.forward(spec.clone()).await {
                Ok(f) => {
                    live.add_tunnel(f, true);
                }
                Err(e) => errors.push(TunnelError {
                    tunnel: spec.describe(),
                    error: e.into(),
                }),
            }
        }
    }
    (list(live), errors)
}

pub(crate) fn require_ssh(
    live: &LiveSession,
) -> Result<std::sync::Arc<termx_ssh::SshConnection>, CmdError> {
    live.ssh()
        .ok_or_else(|| CmdError::new("notSsh", "solo las sesiones SSH tienen túneles y SFTP"))
}

#[tauri::command]
pub fn tunnels_list(
    state: State<'_, AppState>,
    id: SessionId,
) -> Result<Vec<TunnelInfo>, CmdError> {
    Ok(list(session(&state, id)?.as_ref()))
}

#[tauri::command]
pub async fn tunnel_add(
    state: State<'_, AppState>,
    id: SessionId,
    spec: TunnelSpec,
) -> Result<Vec<TunnelInfo>, CmdError> {
    crate::edition::require(crate::edition::Capability::Tunnels)?;
    spec.validate()?;
    let live = session(&state, id)?;
    let conn = require_ssh(&live)?;
    let forward = to_forward(&spec);
    if live.has_tunnel(&forward) {
        return Err(CmdError::new("exists", "ese túnel ya está abierto"));
    }
    state.check_tunnels(1)?;
    let f = conn.forward(forward).await?;
    live.add_tunnel(f, false);
    Ok(list(&live))
}

#[tauri::command]
pub async fn tunnel_remove(
    state: State<'_, AppState>,
    id: SessionId,
    tunnel: u32,
) -> Result<Vec<TunnelInfo>, CmdError> {
    let live = session(&state, id)?;
    if let Some(f) = live.take_tunnel(tunnel) {
        f.stop().await;
    }
    Ok(list(&live))
}
