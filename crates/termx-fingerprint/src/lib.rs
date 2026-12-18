//! # termx-fingerprint
//!
//! Motor de detección **pasiva** de fabricante, sistema operativo y modo de CLI.
//!
//! * No hace I/O ni usa `async`: es una máquina de estados pura que el gestor de
//!   conexiones alimenta con los mismos bytes que se envían a xterm.js.
//! * Nunca envía comandos al equipo (detección 100 % pasiva).
//! * Trabaja en cascada: banner SSH → prompt → errores de sintaxis → metadatos manuales.
//! * Solo evalúa el prompt sobre la última línea incompleta (≤ 256 bytes), así que el
//!   coste por paquete es O(tamaño del paquete) + unas pocas regex sobre texto corto.

mod ansi;
mod model;
mod rules;

use std::collections::VecDeque;

pub use ansi::AnsiStripper;
pub use model::{ExecMode, Fingerprint, Layer, ManualHint, NetOs, Vendor};
use rules::PromptMatch;

const MAX_PROMPT_LEN: usize = 256;
const MAX_ERROR_LINE_LEN: usize = 512;
const MAX_PARTIAL_LEN: usize = 4096;

/// Motor de fingerprinting de **una** sesión.
#[derive(Debug)]
pub struct FingerprintEngine {
    stripper: AnsiStripper,
    scratch: Vec<u8>,
    partial: Vec<u8>,
    lines: VecDeque<String>,
    max_lines: usize,

    banner: Option<(Vendor, NetOs, f32)>,
    prompt: Option<PromptMatch>,
    error: Option<Vendor>,
    /// Capa 2b: MOTD / `show version` / avisos, con el nº de línea en que se vio.
    text: Option<(&'static [Vendor], u64)>,
    manual: Option<ManualHint>,
    /// Líneas completas recibidas y línea en la que se aceptó el último prompt.
    line_no: u64,
    prompt_line: u64,
    /// CR sin LF todavía: si llega otro carácter, el cursor volvió al principio de la
    /// línea y lo que siga la sobrescribe (redibujado del prompt).
    pending_cr: bool,

    current: Fingerprint,
}

impl Default for FingerprintEngine {
    fn default() -> Self {
        Self::new(None)
    }
}

impl FingerprintEngine {
    pub fn new(manual: Option<ManualHint>) -> Self {
        let mut engine = Self {
            stripper: AnsiStripper::default(),
            scratch: Vec::with_capacity(4096),
            partial: Vec::with_capacity(256),
            lines: VecDeque::with_capacity(200),
            max_lines: 200,
            banner: None,
            prompt: None,
            error: None,
            text: None,
            manual,
            line_no: 0,
            prompt_line: 0,
            pending_cr: false,
            current: Fingerprint::default(),
        };
        engine.resolve();
        engine
    }

    /// Resultado consolidado actual.
    pub fn current(&self) -> &Fingerprint {
        &self.current
    }

    /// Capa 4: el usuario cambia la etiqueta Vendor/OS de la sesión.
    pub fn set_manual_hint(&mut self, hint: Option<ManualHint>) -> Option<Fingerprint> {
        self.manual = hint;
        self.resolve()
    }

    /// Capa 1: banner de identificación del servidor (`SSH-2.0-...`).
    /// Devuelve `Some` si el fingerprint consolidado cambió.
    pub fn on_banner(&mut self, banner: &str) -> Option<Fingerprint> {
        self.banner = rules::match_banner(banner).map(|r| (r.vendor, r.os, r.confidence));
        self.resolve()
    }

    /// Capas 2 y 3: alimenta el motor con salida cruda del PTY (con ANSI, `\r`, etc.).
    /// Devuelve `Some` si el fingerprint consolidado cambió.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<Fingerprint> {
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        self.stripper.feed(bytes, &mut scratch);

        let mut changed = false;
        for &b in &scratch {
            if self.pending_cr && b != b'\n' && b != b'\r' {
                // `\r` seguido de texto: el equipo redibuja la línea desde la columna 0.
                self.partial.clear();
            }
            self.pending_cr = b == b'\r';
            match b {
                b'\n' => changed |= self.finish_line(),
                b'\r' => {}
                0x08 => {
                    self.partial.pop();
                }
                b if b < 0x20 && b != b'\t' => {}
                b => {
                    if self.partial.len() >= MAX_PARTIAL_LEN {
                        self.partial.drain(..MAX_PARTIAL_LEN / 2);
                    }
                    self.partial.push(b);
                }
            }
        }
        self.scratch = scratch;

        let prompt_changed = self.evaluate_prompt();
        if changed || prompt_changed {
            self.resolve()
        } else {
            None
        }
    }

    /// Últimas `n` líneas de texto plano (sin ANSI), incluida la línea del prompt.
    /// Es lo que se entrega como contexto al adaptador de IA.
    pub fn recent_lines(&self, n: usize) -> Vec<String> {
        let partial =
            (!self.partial.is_empty()).then(|| String::from_utf8_lossy(&self.partial).into_owned());
        let take = n.saturating_sub(partial.is_some() as usize);
        let start = self.lines.len().saturating_sub(take);
        self.lines.range(start..).cloned().chain(partial).collect()
    }

    /// Cierra la línea actual. Devuelve `true` si cambió alguna evidencia.
    fn finish_line(&mut self) -> bool {
        let line = String::from_utf8_lossy(&self.partial)
            .trim_end()
            .to_string();
        self.partial.clear();
        let mut changed = false;
        // Prompt + Enter en el mismo paquete (p. ej. comandos pegados) también cuenta.
        if line.len() <= MAX_PROMPT_LEN {
            if let Some(m) = rules::match_prompt(&line, self.lines.back().map(String::as_str)) {
                changed |= self.accept_prompt(m);
            }
        }
        if line.len() <= MAX_ERROR_LINE_LEN {
            if let Some(vendor) = rules::match_error(&line) {
                self.error = Some(vendor);
                changed = true;
            } else if let Some(vendors) = rules::match_text(&line) {
                self.text = Some((vendors, self.line_no));
                changed = true;
            }
        }
        self.line_no += 1;
        if self.lines.len() == self.max_lines {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        changed
    }

    fn evaluate_prompt(&mut self) -> bool {
        if self.partial.is_empty() || self.partial.len() > MAX_PROMPT_LEN {
            return false;
        }
        let text = String::from_utf8_lossy(&self.partial);
        let prev = self.lines.back().map(String::as_str);
        let Some(m) = rules::match_prompt(&text, prev) else {
            return false;
        };
        self.accept_prompt(m)
    }

    fn accept_prompt(&mut self, mut m: PromptMatch) -> bool {
        // Hostname con guiones en vista de sistema VRP: si ya lo conocíamos por la vista
        // de usuario (<PE-HW-01>), lo conservamos en lugar del heurístico.
        let known = self.prompt.as_ref().and_then(|p| p.hostname.as_deref());
        if let (Some(known), Some(new)) = (known, m.hostname.as_deref()) {
            if known != new && known.starts_with(new) {
                m.hostname = Some(known.to_string());
            }
        }
        if self.prompt.as_ref() == Some(&m) {
            return false;
        }
        // Cambio de familia = probablemente saltamos a otro equipo (bastion → router):
        // la evidencia de errores anterior ya no aplica.
        if self.prompt.as_ref().is_some_and(|p| p.family != m.family) {
            self.error = None;
            // El MOTD del equipo nuevo llega antes que su primer prompt: solo se conserva
            // lo visto después del último prompt del equipo anterior.
            if self.text.is_some_and(|(_, at)| at < self.prompt_line) {
                self.text = None;
            }
        }
        self.prompt = Some(m);
        self.prompt_line = self.line_no;
        true
    }

    /// Consolida la evidencia de las 4 capas. Devuelve `Some` solo si hubo cambio.
    fn resolve(&mut self) -> Option<Fingerprint> {
        let next = self.compute();
        if next == self.current {
            return None;
        }
        self.current = next.clone();
        Some(next)
    }

    fn compute(&self) -> Fingerprint {
        let manual = self.manual.filter(|m| m.vendor != Vendor::Unknown);
        let (mode, hostname, family) = match &self.prompt {
            Some(p) => (p.mode, p.hostname.clone(), Some(p.family)),
            None => (ExecMode::Unknown, None, None),
        };

        let (vendor, confidence, source) = if let Some(m) = manual.filter(|m| m.force) {
            (m.vendor, 1.0, Some(Layer::Manual))
        } else if let Some(family) = family {
            let candidates = family.candidates();
            let fits = |v: &Vendor| candidates.contains(v);
            let text = self
                .text
                .and_then(|(vendors, _)| vendors.iter().copied().find(|v| fits(v)));
            if let Some(v) = self.error.filter(fits) {
                (v, 0.95, Some(Layer::ErrorHeuristic))
            } else if let Some(v) = text {
                (v, 0.9, Some(Layer::Prompt))
            } else if let Some((v, _, _)) = self.banner.filter(|(v, _, _)| fits(v)) {
                (v, 0.9, Some(Layer::Handshake))
            } else if let Some(m) = manual.filter(|m| fits(&m.vendor)) {
                (m.vendor, 0.85, Some(Layer::Manual))
            } else {
                let conf = if candidates.len() == 1 { 0.8 } else { 0.6 };
                (candidates[0], conf, Some(Layer::Prompt))
            }
        } else if let Some(v) = self.error {
            (v, 0.7, Some(Layer::ErrorHeuristic))
        } else if let Some(&[v]) = self.text.map(|(vendors, _)| vendors) {
            (v, 0.6, Some(Layer::Prompt))
        } else if let Some((v, _, c)) = self.banner {
            (v, c, Some(Layer::Handshake))
        } else if let Some(m) = manual {
            (m.vendor, 0.5, Some(Layer::Manual))
        } else {
            (Vendor::Unknown, 0.0, None)
        };

        let os = match (family, manual) {
            (_, Some(m)) if m.force && m.os != NetOs::Unknown => m.os,
            (Some(f), _) => f.os_for(vendor),
            (None, _) => match self.banner {
                Some((v, os, _)) if v == vendor => os,
                _ => rules::default_os(vendor),
            },
        };

        Fingerprint {
            vendor,
            os,
            mode,
            hostname,
            confidence,
            vendor_source: source,
        }
    }
}

#[cfg(test)]
mod tests;
