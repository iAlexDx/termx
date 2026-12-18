//! Ciclo de vida de una sesión SSH interactiva.

use bytes::Bytes;
use serde::Serialize;
use std::sync::Mutex;
use termx_fingerprint::{Fingerprint, ManualHint};
use termx_ssh::{PtyEvent, PtyWriter, SshConfig, SshConnection, SshError};

use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::fingerprint::{FingerprintHandle, status_line};

/// Tope de un lote de salida hacia la UI. Agrupar reduce mucho el número de
/// mensajes IPC cuando llega un volcado grande (`show run`, `cat` de un log).
pub const MAX_BATCH_BYTES: usize = 64 * 1024;

/// Destino de la salida de una sesión. Se llama siempre desde la tarea de la
/// sesión, nunca desde la UI, así que las implementaciones no deben bloquear.
pub trait SessionSink: Send + 'static {
    /// Bytes crudos del PTY, ya agrupados (≤ `MAX_BATCH_BYTES` salvo un único fragmento mayor).
    fn data(&mut self, batch: Vec<u8>);
    /// Eventos de estado: fingerprint nuevo o cierre.
    fn event(&mut self, event: SessionEvent);
}

/// Eventos de estado de una sesión. Serializa como `{"type": "...", ...}` para la UI.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionEvent {
    #[serde(rename_all = "camelCase")]
    Fingerprint {
        fingerprint: Fingerprint,
        /// Texto listo para mostrar: `TermX · Cisco CiscoIos · modo Config · R1 · 95%`.
        status: String,
    },
    #[serde(rename_all = "camelCase")]
    Closed { exit_status: Option<u32> },
}

/// Parámetros del PTY y pista manual de fabricante.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub cols: u32,
    pub rows: u32,
    pub manual_hint: Option<ManualHint>,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            cols: 120,
            rows: 32,
            manual_hint: None,
        }
    }
}

/// Datos de la conexión que la UI muestra al abrir la pestaña.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedInfo {
    pub banner: String,
    pub host_fingerprint: Option<String>,
}

/// Handle de una sesión abierta. Soltarlo sin `close` también la termina.
pub struct SessionHandle {
    pub info: ConnectedInfo,
    writer: PtyWriter,
    fingerprint: FingerprintHandle,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

/// Conecta, autentica, abre el PTY y arranca el bucle de salida hacia `sink`.
pub async fn open(
    cfg: &SshConfig,
    opts: SessionOptions,
    sink: impl SessionSink,
) -> Result<SessionHandle, SshError> {
    let conn = SshConnection::connect(cfg).await?;
    let info = ConnectedInfo {
        banner: conn.server_banner().to_string(),
        host_fingerprint: conn.host_fingerprint().map(str::to_string),
    };
    let fingerprint = FingerprintHandle::spawn(opts.manual_hint);
    fingerprint.set_banner(&info.banner).await;
    let pty = conn.open_pty(&cfg.term, opts.cols, opts.rows).await?;
    let writer = pty.writer.clone();

    let (stop_tx, stop_rx) = oneshot::channel();
    let task = tokio::spawn(output_loop(
        conn,
        pty.events,
        fingerprint.clone(),
        sink,
        stop_rx,
    ));

    Ok(SessionHandle {
        info,
        writer,
        fingerprint,
        stop: Mutex::new(Some(stop_tx)),
        task: Mutex::new(Some(task)),
    })
}

async fn output_loop(
    conn: SshConnection,
    mut events: tokio::sync::mpsc::Receiver<PtyEvent>,
    fp: FingerprintHandle,
    mut sink: impl SessionSink,
    mut stop: oneshot::Receiver<()>,
) {
    let mut updates = fp.subscribe();
    let exit_status = loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(PtyEvent::Data(first)) => {
                    // Agrupar todo lo que ya esté en cola, sin esperar a más.
                    let mut pending_close = None;
                    let mut batch = Vec::with_capacity(first.len());
                    push_chunk(&mut batch, &fp, first);
                    while batch.len() < MAX_BATCH_BYTES {
                        match events.try_recv() {
                            Ok(PtyEvent::Data(chunk)) => push_chunk(&mut batch, &fp, chunk),
                            Ok(PtyEvent::Closed { exit_status }) => {
                                pending_close = Some(exit_status);
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    sink.data(batch);
                    if let Some(code) = pending_close {
                        break code;
                    }
                }
                Some(PtyEvent::Closed { exit_status }) => break exit_status,
                None => break None,
            },
            Ok(()) = updates.changed() => {
                let fingerprint = updates.borrow_and_update().clone();
                let status = status_line(&fingerprint);
                sink.event(SessionEvent::Fingerprint { fingerprint, status });
            }
            _ = &mut stop => break None,
        }
    };
    let _ = conn.disconnect().await;
    sink.event(SessionEvent::Closed { exit_status });
}

fn push_chunk(batch: &mut Vec<u8>, fp: &FingerprintHandle, chunk: Bytes) {
    batch.extend_from_slice(&chunk);
    fp.observe(&chunk);
}

impl SessionHandle {
    /// Teclado, pegado o snippet → PTY.
    pub async fn write(&self, data: impl Into<Bytes>) -> Result<(), SshError> {
        self.writer.write(data).await
    }

    /// Lo llama la UI cuando el addon `fit` de xterm.js recalcula columnas y filas.
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<(), SshError> {
        self.writer.resize(cols, rows).await
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint.current()
    }

    pub async fn set_manual_hint(&self, hint: Option<ManualHint>) {
        self.fingerprint.set_manual_hint(hint).await;
    }

    /// Cierra el canal, desconecta y espera a que el sink reciba `Closed`.
    /// Llamarlo dos veces, o tras un cierre del servidor, no hace nada.
    pub async fn close(&self) {
        self.signal_stop();
        let task = self.task.lock().ok().and_then(|mut t| t.take());
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    fn signal_stop(&self) {
        if let Some(stop) = self.stop.lock().ok().and_then(|mut s| s.take()) {
            let _ = stop.send(());
        }
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        self.signal_stop();
    }
}
