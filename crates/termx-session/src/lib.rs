//! # termx-session
//!
//! Une las piezas de una sesión interactiva sin saber nada de la UI. El transporte
//! puede ser SSH (también a través de bastiones), Telnet o un puerto serie: los tres
//! entregan el mismo flujo de [`termx_core::TermEvent`].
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
pub mod logname;
pub mod multiexec;
mod runtime;

pub use fingerprint::{FingerprintHandle, SessionSnapshot, status_line};
pub use log::{LogConfig, LogOptions, NameVars, SessionLogger};
pub use runtime::{
    CloseReason, ConnectedInfo, HIGH_WATERMARK, LOW_WATERMARK, MAX_BATCH_BYTES, SessionError,
    SessionEvent, SessionHandle, SessionOptions, SessionSink, Target, open, open_target,
};
pub use termx_core::Protocol;
