//! # termx-core
//!
//! Tipos que comparten todos los transportes de terminal (SSH, Telnet, Serial), para
//! que `termx-session` trate igual a cualquiera de ellos sin que los crates de
//! transporte dependan unos de otros.

use bytes::Bytes;

/// Evento de salida de un terminal remoto, venga de un PTY SSH, de un socket Telnet o
/// de un puerto serie.
#[derive(Debug, Clone)]
pub enum TermEvent {
    Data(Bytes),
    /// `clean = false`: el transporte se cayó sin cierre ordenado (red, cable, keepalive).
    Closed {
        exit_status: Option<u32>,
        clean: bool,
    },
}

/// Protocolo de una sesión de terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Ssh,
    Telnet,
    Serial,
    /// Shell del propio equipo (PowerShell, cmd, bash…) en un PTY local.
    Local,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Telnet => "telnet",
            Self::Serial => "serial",
            Self::Local => "local",
        }
    }
}
