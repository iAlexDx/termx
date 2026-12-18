//! # termx-scripting
//!
//! Automatización contra una sesión abierta de TermX, en dos lenguajes con la misma API:
//!
//! | Lua (embebido, aislado)            | Python (proceso externo)            | Qué hace |
//! |------------------------------------|-------------------------------------|----------|
//! | `termx.send("show ver\r")`         | `termx.send("show ver\r")`          | Escribe en la sesión tal cual |
//! | `termx.cmd("show version")`        | `termx.cmd("show version")`         | Envía + Enter, pasa la paginación (`--More--`) y devuelve la salida hasta el prompt |
//! | `termx.expect("#%s*$", 10)`        | `termx.expect(r"#\s*$", 10)`        | Espera una regex en la salida (segundos); devuelve `{match, before, groups}` o `nil`/`None` |
//! | `termx.wait(0.5)`                  | `termx.wait(0.5)`                   | Pausa |
//! | `termx.log("texto")` / `print`     | `termx.log("texto")` / `print`      | Mensaje en el panel de scripts (no va al equipo) |
//! | `termx.session()`                  | `termx.session()`                   | `{name, protocol, vendor, mode, hostname}` del fingerprint |
//!
//! Las regex son las del crate `regex` de Rust en los dos lenguajes (sin retroceso: una regex
//! mala no congela nada). La salida que ven los scripts va sin secuencias ANSI ni `\r`.
//!
//! **Lua** corre en un hilo de bloqueo de Tokio, sin `io`, `os`, `package` ni `debug`, con
//! tope de memoria y cancelable en cualquier instrucción. **Python** es el intérprete del
//! sistema (`python3`, `python` o `py -3`), con un módulo `termx` que habla JSON-RPC por
//! stdin/stdout; cancelar mata el proceso.

mod lua;
mod ops;
mod python;

pub use python::find_python;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, watch};

pub use ops::strip_ansi;

/// Datos de la sesión que un script puede consultar.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionInfo {
    pub name: String,
    pub protocol: String,
    pub vendor: Option<String>,
    pub mode: Option<String>,
    pub hostname: Option<String>,
}

/// Lo que la app ofrece a un script: escribir en la sesión, su salida y sus datos.
#[async_trait::async_trait]
pub trait ScriptHost: Send + Sync + 'static {
    async fn send(&self, data: Bytes) -> Result<(), String>;
    /// Salida cruda de la sesión desde este momento.
    fn subscribe(&self) -> broadcast::Receiver<Bytes>;
    fn info(&self) -> SessionInfo;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Lua,
    Python,
}

impl Language {
    pub fn from_file_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".lua") {
            Some(Self::Lua)
        } else if lower.ends_with(".py") {
            Some(Self::Python)
        } else {
            None
        }
    }
}

/// Lo que el panel de scripts muestra mientras corre.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ScriptEvent {
    /// `termx.log` / `print`.
    Log { text: String },
    /// Algo enviado a la sesión (para el registro del panel).
    Sent { text: String },
    /// Salida de error del intérprete (Python: stderr).
    Stderr { text: String },
    #[serde(rename_all = "camelCase")]
    Finished {
        ok: bool,
        cancelled: bool,
        error: Option<String>,
        elapsed_ms: u64,
    },
}

/// Límites de una ejecución.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Memoria máxima del estado Lua.
    pub lua_memory: usize,
    /// Tiempo máximo por defecto de `expect`/`cmd` si el script no lo da.
    pub default_timeout: Duration,
    /// Intérprete de Python; `None` = buscar `python3`, `python`, `py -3`.
    pub python: Option<String>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            lua_memory: 64 * 1024 * 1024,
            default_timeout: Duration::from_secs(10),
            python: None,
        }
    }
}

/// Ejecución en curso. Soltarla no la para: para eso, [`ScriptRun::cancel`].
pub struct ScriptRun {
    cancel: watch::Sender<bool>,
    done: tokio::task::JoinHandle<()>,
}

impl ScriptRun {
    pub fn cancel(&self) {
        let _ = self.cancel.send(true);
    }

    pub fn is_finished(&self) -> bool {
        self.done.is_finished()
    }

    /// Espera a que termine (pruebas).
    pub async fn wait(self) {
        let _ = self.done.await;
    }
}

/// Arranca un script contra `host`. Los eventos llegan por `events`; el último siempre es
/// [`ScriptEvent::Finished`]. Debe llamarse dentro del runtime de Tokio.
pub fn run(
    language: Language,
    source: String,
    host: Arc<dyn ScriptHost>,
    limits: Limits,
    events: mpsc::UnboundedSender<ScriptEvent>,
) -> ScriptRun {
    let (cancel, cancelled) = watch::channel(false);
    let started = std::time::Instant::now();
    let ops = Arc::new(ops::Ops::new(host, events.clone(), cancelled, &limits));
    let done = tokio::spawn(async move {
        let result = match language {
            Language::Lua => lua::run(source, ops.clone(), limits.lua_memory).await,
            Language::Python => python::run(source, ops.clone(), limits.python.clone()).await,
        };
        let cancelled = ops.is_cancelled();
        let (ok, error) = match result {
            Ok(()) => (true, None),
            Err(_) if cancelled => (false, None),
            Err(e) => (false, Some(e)),
        };
        let _ = events.send(ScriptEvent::Finished {
            ok,
            cancelled,
            error,
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    });
    ScriptRun { cancel, done }
}

#[cfg(test)]
mod tests;
