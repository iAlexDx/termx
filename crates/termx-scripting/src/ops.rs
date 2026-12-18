//! Operaciones comunes a Lua y Python: enviar, esperar texto, comandos con paginación.

use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use bytes::Bytes;
use regex::Regex;
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, watch};

use crate::{Limits, ScriptEvent, ScriptHost, SessionInfo};

/// Tope del texto pendiente de leer: lo más viejo se descarta.
const MAX_BUFFER: usize = 1024 * 1024;

static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-9;?<=>]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][0-9A-Za-z]|\x1b[@-Z\\-_=>]")
        .expect("regex ANSI")
});

/// Prompt de casi cualquier CLI al final del texto: `R1#`, `<HW>`, `[edit]…#`, `user@host:~$`,
/// `[admin@MikroTik] >`, `FGT #`, `A:PE1#`.
static PROMPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\n)[^\n]{0,120}[>#$%\]]\s?$").expect("regex prompt"));

/// Paginadores: Cisco/Aruba `--More--`, Huawei/Comware `---- More ----`, Junos `---(more)---`,
/// FortiOS `--More--`, MikroTik `-- [Q quit|D dump|down]`, genéricos «Press any key».
static PAGER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:-+\s*\(?more(?:\s+\d+%)?\)?\s*-+|<--- more --->|press any key[^\n]*|-- \[q quit\|d dump\|down\])\s*$")
        .expect("regex paginador")
});

/// Quita secuencias ANSI, `\r` y retrocesos simples.
pub fn strip_ansi(text: &str) -> String {
    let clean = ANSI.replace_all(text, "");
    let mut out = String::with_capacity(clean.len());
    for c in clean.chars() {
        match c {
            '\r' | '\x07' | '\0' => {}
            '\x08' => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Match {
    #[serde(rename = "match")]
    pub matched: String,
    pub before: String,
    pub groups: Vec<Option<String>>,
}

pub struct Ops {
    host: Arc<dyn ScriptHost>,
    events: mpsc::UnboundedSender<ScriptEvent>,
    cancelled: watch::Receiver<bool>,
    rx: tokio::sync::Mutex<broadcast::Receiver<Bytes>>,
    /// Salida sin ANSI aún no consumida por `expect`/`cmd`.
    buffer: Mutex<String>,
    /// Bytes de una secuencia UTF-8 partida entre fragmentos.
    partial: Mutex<Vec<u8>>,
    pub default_timeout: Duration,
}

impl Ops {
    pub fn new(
        host: Arc<dyn ScriptHost>,
        events: mpsc::UnboundedSender<ScriptEvent>,
        cancelled: watch::Receiver<bool>,
        limits: &Limits,
    ) -> Self {
        let rx = host.subscribe();
        Self {
            host,
            events,
            cancelled,
            rx: tokio::sync::Mutex::new(rx),
            buffer: Mutex::default(),
            partial: Mutex::default(),
            default_timeout: limits.default_timeout,
        }
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    pub fn event(&self, e: ScriptEvent) {
        let _ = self.events.send(e);
    }

    pub fn log(&self, text: String) {
        self.event(ScriptEvent::Log { text });
    }

    pub fn info(&self) -> SessionInfo {
        self.host.info()
    }

    async fn cancelled(&self) {
        let mut c = self.cancelled.clone();
        let _ = c.wait_for(|v| *v).await;
    }

    pub async fn send(&self, text: &str) -> Result<(), String> {
        if self.is_cancelled() {
            return Err("cancelado".into());
        }
        self.event(ScriptEvent::Sent { text: text.into() });
        self.host
            .send(Bytes::copy_from_slice(text.as_bytes()))
            .await
    }

    pub async fn wait(&self, secs: f64) -> Result<(), String> {
        let d = Duration::from_secs_f64(secs.clamp(0.0, 24.0 * 3600.0));
        tokio::select! {
            _ = tokio::time::sleep(d) => Ok(()),
            _ = self.cancelled() => Err("cancelado".into()),
        }
    }

    /// Pasa lo recibido al búfer. `false` si la sesión se cerró.
    fn absorb(&self, chunk: &[u8]) {
        let mut partial = self.partial.lock().expect("lock");
        partial.extend_from_slice(chunk);
        let valid = match std::str::from_utf8(&partial) {
            Ok(_) => partial.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => partial.len(),
        };
        let text = String::from_utf8_lossy(&partial[..valid]).into_owned();
        partial.drain(..valid);
        drop(partial);
        let mut buf = self.buffer.lock().expect("lock");
        buf.push_str(&strip_ansi(&text));
        if buf.len() > MAX_BUFFER {
            let mut cut = buf.len() - MAX_BUFFER;
            while !buf.is_char_boundary(cut) {
                cut += 1;
            }
            buf.drain(..cut);
        }
    }

    /// Espera nueva salida o hasta `deadline`. `Ok(false)` = se acabó el tiempo.
    async fn more(&self, deadline: tokio::time::Instant) -> Result<bool, String> {
        let mut rx = self.rx.lock().await;
        tokio::select! {
            r = rx.recv() => match r {
                Ok(chunk) => { self.absorb(&chunk); Ok(true) }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    self.log(format!("[TermX] el script se atrasó y perdió {n} fragmentos de salida"));
                    Ok(true)
                }
                Err(broadcast::error::RecvError::Closed) => Err("la sesión se cerró".into()),
            },
            _ = tokio::time::sleep_until(deadline) => Ok(false),
            _ = self.cancelled() => Err("cancelado".into()),
        }
    }

    /// Recoge lo que ya esté en cola sin esperar.
    fn drain_ready(&self, rx: &mut broadcast::Receiver<Bytes>) {
        while let Ok(chunk) = rx.try_recv() {
            self.absorb(&chunk);
        }
    }

    fn compile(pattern: &str) -> Result<Regex, String> {
        Regex::new(pattern).map_err(|e| format!("regex inválida: {e}"))
    }

    /// Espera `pattern` en la salida. Consume hasta el final de la coincidencia.
    pub async fn expect(
        &self,
        pattern: &str,
        timeout: Option<f64>,
    ) -> Result<Option<Match>, String> {
        let re = Self::compile(pattern)?;
        let deadline = tokio::time::Instant::now() + self.timeout(timeout);
        loop {
            {
                let mut rx = self.rx.lock().await;
                self.drain_ready(&mut rx);
            }
            if let Some(m) = self.take_match(&re) {
                return Ok(Some(m));
            }
            if !self.more(deadline).await? {
                return Ok(None);
            }
        }
    }

    fn take_match(&self, re: &Regex) -> Option<Match> {
        let mut buf = self.buffer.lock().expect("lock");
        let caps = re.captures(&buf)?;
        let whole = caps.get(0)?;
        let m = Match {
            matched: whole.as_str().to_string(),
            before: buf[..whole.start()].to_string(),
            groups: caps
                .iter()
                .skip(1)
                .map(|g| g.map(|g| g.as_str().to_string()))
                .collect(),
        };
        let end = whole.end();
        buf.drain(..end);
        Some(m)
    }

    fn timeout(&self, secs: Option<f64>) -> Duration {
        secs.filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| Duration::from_secs_f64(s.min(24.0 * 3600.0)))
            .unwrap_or(self.default_timeout)
    }

    /// Envía `command` + Enter y devuelve la salida hasta el prompt, sin el eco del comando
    /// ni el prompt. Responde solo a los paginadores con espacio. `None` = no volvió el prompt.
    pub async fn cmd(
        &self,
        command: &str,
        prompt: Option<&str>,
        timeout: Option<f64>,
    ) -> Result<Option<String>, String> {
        let prompt = match prompt {
            Some(p) => Some(Self::compile(p)?),
            None => None,
        };
        // Lo que había antes del comando no forma parte de su salida.
        {
            let mut rx = self.rx.lock().await;
            self.drain_ready(&mut rx);
        }
        self.buffer.lock().expect("lock").clear();
        self.send(&format!("{command}\r")).await?;
        let deadline = tokio::time::Instant::now() + self.timeout(timeout);
        let mut collected = String::new();
        // Tras pasar página, el equipo borra el paginador con espacios: se descartan.
        let mut after_pager = false;
        loop {
            if !self.more(deadline).await? {
                return Ok(None);
            }
            {
                let mut rx = self.rx.lock().await;
                self.drain_ready(&mut rx);
            }
            if after_pager {
                let mut buf = self.buffer.lock().expect("lock");
                let blank = buf.len() - buf.trim_start_matches(' ').len();
                if blank < buf.len() {
                    buf.drain(..blank);
                    after_pager = false;
                }
            }
            let pager = {
                let mut buf = self.buffer.lock().expect("lock");
                match PAGER.find(&buf) {
                    Some(m) => {
                        let start = m.start();
                        collected.push_str(buf[..start].trim_end_matches([' ', '\t']));
                        buf.clear();
                        true
                    }
                    None => false,
                }
            };
            if pager {
                // Pasar de página: espacio, sin registrarlo como envío del script.
                self.host.send(Bytes::from_static(b" ")).await?;
                after_pager = true;
                continue;
            }
            let found = {
                let buf = self.buffer.lock().expect("lock");
                let end = match &prompt {
                    Some(re) => re.find(&buf).map(|m| (m.start(), m.end())),
                    None => PROMPT.find(&buf).map(|m| (m.start(), m.end())),
                };
                end.map(|(s, e)| (buf[..s].to_string(), e))
            };
            if let Some((before, end)) = found {
                // El prompt por defecto debe estar al final: si llega más texto, no era el prompt.
                let settled = prompt.is_some() || {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let mut rx = self.rx.lock().await;
                    self.drain_ready(&mut rx);
                    self.buffer.lock().expect("lock").len() == end
                };
                if settled {
                    self.buffer.lock().expect("lock").drain(..end);
                    collected.push_str(&before);
                    return Ok(Some(clean_output(&collected, command)));
                }
            }
        }
    }
}

/// Quita el eco del comando (primera línea) y líneas en blanco del principio y del final.
fn clean_output(text: &str, command: &str) -> String {
    let text = text.trim_start_matches('\n');
    let text = match text.split_once('\n') {
        Some((first, rest)) if first.trim_end().ends_with(command.trim()) => rest,
        None if text.trim_end().ends_with(command.trim()) => "",
        _ => text,
    };
    // Los paginadores dejan a veces espacios de borrado al principio de la línea.
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
    lines.join("\n").trim_matches('\n').to_string()
}

#[cfg(test)]
pub(crate) fn clean_output_for_test(text: &str, command: &str) -> String {
    clean_output(text, command)
}
