//! # termx-session
//!
//! Une las piezas de una sesión interactiva sin saber nada de la UI:
//!
//! ```text
//!  SshConnection ─► PTY ─► bucle de salida ──lotes de bytes──► SessionSink::data   (pantalla)
//!                            └─try_send─► FingerprintActor ─► SessionSink::event   (barra/pestaña)
//!                            └─try_send─► SessionLogger ─► archivo con marcas de tiempo
//!  SessionHandle ─► write / resize / ack / close                                   (teclado, fit, xterm)
//! ```
//!
//! La app de escritorio (Tauri) implementa `SessionSink` con dos `ipc::Channel`;
//! los tests lo implementan con canales Tokio. Así la lógica se prueba sin ventana.

pub mod fingerprint;
pub mod log;
mod runtime;

pub use fingerprint::{FingerprintHandle, SessionSnapshot, status_line};
pub use log::{LogOptions, SessionLogger};
pub use runtime::{
    CloseReason, ConnectedInfo, HIGH_WATERMARK, LOW_WATERMARK, MAX_BATCH_BYTES, SessionEvent,
    SessionHandle, SessionOptions, SessionSink, open,
};
