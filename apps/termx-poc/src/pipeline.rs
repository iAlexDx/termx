//! Actor de fingerprinting por sesión.
//!
//! ```text
//!  PTY ──bytes──► [salida a pantalla]            (camino caliente, nunca espera)
//!        └─try_send─► mpsc ─► FingerprintActor ─► watch<Fingerprint>  (UI: barra de estado)
//!                                   ▲
//!          ContextRequest(oneshot) ─┘  (solo cuando el usuario invoca al copiloto)
//! ```
//!
//! El camino de salida usa `try_send`: si el actor se retrasa se descartan fragmentos
//! para el *análisis*, nunca para la pantalla. El fingerprinting es "best effort".

use bytes::Bytes;
use termx_fingerprint::{Fingerprint, FingerprintEngine, ManualHint};
use tokio::sync::{mpsc, oneshot, watch};

/// Instantánea que se entrega al adaptador de IA (independiente del crate `termx-ai`).
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub fingerprint: Fingerprint,
    pub recent_lines: Vec<String>,
}

enum Command {
    Banner(String),
    Hint(Option<ManualHint>),
    Snapshot {
        lines: usize,
        reply: oneshot::Sender<SessionSnapshot>,
    },
}

/// Handle clonable hacia el actor.
#[derive(Clone)]
pub struct FingerprintHandle {
    data_tx: mpsc::Sender<Bytes>,
    cmd_tx: mpsc::Sender<Command>,
    state: watch::Receiver<Fingerprint>,
}

impl FingerprintHandle {
    /// Lanza el actor en una tarea Tokio propia.
    pub fn spawn(manual: Option<ManualHint>) -> Self {
        let (data_tx, mut data_rx) = mpsc::channel::<Bytes>(512);
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<Command>(16);
        let mut engine = FingerprintEngine::new(manual);
        let (state_tx, state) = watch::channel(engine.current().clone());

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    Some(cmd) = cmd_rx.recv() => match cmd {
                        Command::Banner(b) => publish(&state_tx, engine.on_banner(&b)),
                        Command::Hint(h) => publish(&state_tx, engine.set_manual_hint(h)),
                        Command::Snapshot { lines, reply } => {
                            // Procesar antes lo ya recibido para que la instantánea esté al día.
                            while let Ok(chunk) = data_rx.try_recv() {
                                publish(&state_tx, engine.feed(&chunk));
                            }
                            let _ = reply.send(SessionSnapshot {
                                fingerprint: engine.current().clone(),
                                recent_lines: engine.recent_lines(lines),
                            });
                        }
                    },
                    chunk = data_rx.recv() => match chunk {
                        Some(chunk) => publish(&state_tx, engine.feed(&chunk)),
                        None => break, // la sesión terminó
                    },
                }
            }
        });

        Self {
            data_tx,
            cmd_tx,
            state,
        }
    }

    /// Camino caliente: nunca bloquea al lector del PTY.
    pub fn observe(&self, chunk: &Bytes) {
        let _ = self.data_tx.try_send(chunk.clone()); // Bytes::clone = incremento de refcount
    }

    pub async fn set_banner(&self, banner: &str) {
        let _ = self.cmd_tx.send(Command::Banner(banner.to_string())).await;
    }

    pub async fn set_manual_hint(&self, hint: Option<ManualHint>) {
        let _ = self.cmd_tx.send(Command::Hint(hint)).await;
    }

    /// Suscripción para la UI (barra de estado, color de pestaña, Multi-Exec por fabricante…).
    pub fn subscribe(&self) -> watch::Receiver<Fingerprint> {
        self.state.clone()
    }

    pub fn current(&self) -> Fingerprint {
        self.state.borrow().clone()
    }

    /// Instantánea bajo demanda para el copiloto. Si la IA está apagada nadie la llama.
    pub async fn snapshot(&self, lines: usize) -> Option<SessionSnapshot> {
        let (reply, rx) = oneshot::channel();
        self.cmd_tx
            .send(Command::Snapshot { lines, reply })
            .await
            .ok()?;
        rx.await.ok()
    }
}

fn publish(tx: &watch::Sender<Fingerprint>, changed: Option<Fingerprint>) {
    if let Some(fp) = changed {
        let _ = tx.send(fp);
    }
}

/// Puente entre el mundo del fingerprinting y el DTO del módulo de IA.
/// Vive en la app, no en ninguno de los dos crates: así permanecen desacoplados.
#[cfg(feature = "ai")]
pub fn to_ai_context(s: &SessionSnapshot) -> termx_ai::DeviceContext {
    let fp = &s.fingerprint;
    let name = |v: &dyn std::fmt::Debug| format!("{v:?}");
    termx_ai::DeviceContext {
        vendor: name(&fp.vendor),
        os: name(&fp.os),
        mode: name(&fp.mode),
        hostname: fp.hostname.clone(),
        recent_output: s.recent_lines.clone(),
    }
}

/// Texto corto para título de ventana / barra de estado.
pub fn status_line(fp: &Fingerprint) -> String {
    format!(
        "TermX · {:?} {:?} · modo {:?}{} · {:.0}%",
        fp.vendor,
        fp.os,
        fp.mode,
        fp.hostname
            .as_deref()
            .map(|h| format!(" · {h}"))
            .unwrap_or_default(),
        fp.confidence * 100.0
    )
}
