//! # termx-highlight
//!
//! Resaltado en tiempo real de la salida del equipo: reglas regex → color ANSI.
//!
//! * Va en el camino de salida (`termx-session`), **después** de copiar los bytes
//!   originales al fingerprinting y al log: el log nunca lleva los colores de TermX.
//! * Respeta al equipo: solo pinta texto que el equipo no ha coloreado ya (SGR por
//!   defecto) y se apaga en la pantalla alternativa (vim, top, less, `monitor`).
//! * Usa el crate `regex` (autómatas finitos, sin retroceso): una regla del usuario no
//!   puede congelar la sesión, por mal escrita que esté.
//! * Una palabra partida entre dos lotes se resalta igual: en volcados grandes se
//!   retiene la última palabra incompleta hasta el lote siguiente (o hasta [`Highlighter::flush`]).
//!
//! ```text
//! bytes del PTY ─► VT mínimo (ESC, CSI, OSC, SGR, ?1049h) ─► tramos de texto plano ─► regex ─► SGR + texto + SGR 0
//! ```

mod config;
mod rules;

use std::sync::Arc;

pub use config::{ConfigError, CustomRuleInput, HighlightConfig, RuleView};
pub use rules::{Color, PatternError, Rule, RuleSet, builtin_rules, validate_pattern};
use termx_fingerprint::Vendor;

/// Un lote mayor que esto es un volcado: se puede retener su última palabra.
const BULK_BATCH: usize = 1024;
/// La palabra retenida nunca pasa de aquí (si no, se envía tal cual).
const MAX_HOLD: usize = 64;
/// Una línea de texto más larga que esto se envía sin resaltar.
const MAX_RUN: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Ground,
    Esc,
    /// ESC + intermedio (`ESC ( B`, `ESC # 8`…) hasta el byte final.
    EscIntermediate,
    Csi,
    /// OSC / DCS / APC / PM / SOS: termina en BEL o ESC '\'.
    StringSeq,
    StringSeqEsc,
}

/// Resaltador de **una** sesión. Mantiene el estado VT entre lotes.
#[derive(Debug)]
pub struct Highlighter {
    rules: Arc<RuleSet>,
    vendor: Vendor,
    state: State,
    csi: Vec<u8>,
    /// Texto plano pendiente (sin controles ni escapes).
    run: Vec<u8>,
    /// Atributos SGR activos del equipo (color, negrita, inverso…). Solo se pinta con 0.
    sgr: u16,
    alt_screen: bool,
}

const FG: u16 = 1;
const BG: u16 = 1 << 1;
const BOLD: u16 = 1 << 2;
const ITALIC: u16 = 1 << 3;
const UNDERLINE: u16 = 1 << 4;
const BLINK: u16 = 1 << 5;
const INVERSE: u16 = 1 << 6;
const HIDDEN: u16 = 1 << 7;
const STRIKE: u16 = 1 << 8;

impl Highlighter {
    pub fn new(rules: Arc<RuleSet>) -> Self {
        Self {
            rules,
            vendor: Vendor::Unknown,
            state: State::Ground,
            csi: Vec::with_capacity(16),
            run: Vec::with_capacity(256),
            sgr: 0,
            alt_screen: false,
        }
    }

    /// Reglas nuevas (el usuario cambió la configuración). El estado VT se conserva.
    pub fn set_rules(&mut self, rules: Arc<RuleSet>) {
        self.rules = rules;
    }

    /// Fabricante detectado: activa las reglas propias de ese fabricante.
    pub fn set_vendor(&mut self, vendor: Vendor) {
        self.vendor = vendor;
    }

    /// `true` si hay texto retenido esperando al lote siguiente.
    pub fn has_pending(&self) -> bool {
        !self.run.is_empty()
    }

    /// `true` si la sesión está en la pantalla alternativa (vim, top…).
    pub fn in_alt_screen(&self) -> bool {
        self.alt_screen
    }

    /// Procesa un lote y lo deja, resaltado, en `out`.
    pub fn process(&mut self, input: &[u8], out: &mut Vec<u8>) {
        out.reserve(input.len() + input.len() / 8);
        for &b in input {
            match self.state {
                State::Ground => match b {
                    0x1b => {
                        self.flush_run(out);
                        out.push(b);
                        self.state = State::Esc;
                    }
                    // Texto imprimible (y UTF-8): se acumula.
                    0x20..=0x7e | 0x80..=0xff => {
                        if self.run.len() >= MAX_RUN {
                            out.append(&mut self.run);
                        }
                        self.run.push(b);
                    }
                    // Controles (\r, \n, \b, \t, BEL…): cortan el tramo.
                    _ => {
                        self.flush_run(out);
                        out.push(b);
                    }
                },
                State::Esc => {
                    out.push(b);
                    self.state = match b {
                        b'[' => {
                            self.csi.clear();
                            State::Csi
                        }
                        b']' | b'P' | b'_' | b'^' | b'X' => State::StringSeq,
                        0x20..=0x2f => State::EscIntermediate,
                        _ => State::Ground,
                    };
                }
                State::EscIntermediate => {
                    out.push(b);
                    if (0x30..=0x7e).contains(&b) {
                        self.state = State::Ground;
                    }
                }
                State::Csi => {
                    out.push(b);
                    if (0x40..=0x7e).contains(&b) {
                        self.on_csi(b);
                        self.state = State::Ground;
                    } else if self.csi.len() < 64 {
                        self.csi.push(b);
                    }
                }
                State::StringSeq => {
                    out.push(b);
                    self.state = match b {
                        0x07 => State::Ground,
                        0x1b => State::StringSeqEsc,
                        _ => State::StringSeq,
                    };
                }
                State::StringSeqEsc => {
                    out.push(b);
                    self.state = if b == b'\\' {
                        State::Ground
                    } else {
                        State::StringSeq
                    };
                }
            }
        }
        // Volcado grande: la última palabra puede seguir en el lote siguiente.
        if input.len() >= BULK_BATCH && self.eligible() {
            let keep_from = self
                .run
                .iter()
                .rposition(|b| b.is_ascii_whitespace())
                .map_or(0, |i| i + 1);
            if self.run.len() - keep_from <= MAX_HOLD {
                let tail = self.run.split_off(keep_from);
                self.flush_run(out);
                self.run = tail;
                return;
            }
        }
        self.flush_run(out);
    }

    /// Envía lo retenido (no llegó nada más a tiempo).
    pub fn flush(&mut self, out: &mut Vec<u8>) {
        self.flush_run(out);
    }

    fn eligible(&self) -> bool {
        !self.alt_screen && self.sgr == 0 && !self.rules.is_empty()
    }

    fn on_csi(&mut self, fin: u8) {
        match fin {
            b'm' => self.on_sgr(),
            b'h' | b'l' => {
                if let Some(modes) = self.csi.strip_prefix(b"?") {
                    let alt = modes
                        .split(|&b| b == b';')
                        .any(|m| m == b"1049" || m == b"1047" || m == b"47");
                    if alt {
                        self.alt_screen = fin == b'h';
                    }
                }
            }
            _ => {}
        }
    }

    fn on_sgr(&mut self) {
        let params = std::mem::take(&mut self.csi);
        if params.is_empty() {
            self.sgr = 0;
        }
        let mut it = params.split(|&b| b == b';' || b == b':').map(|p| {
            std::str::from_utf8(p)
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0)
        });
        while let Some(p) = it.next() {
            match p {
                0 => self.sgr = 0,
                1 | 2 => self.sgr |= BOLD,
                22 => self.sgr &= !BOLD,
                3 => self.sgr |= ITALIC,
                23 => self.sgr &= !ITALIC,
                4 | 21 => self.sgr |= UNDERLINE,
                24 => self.sgr &= !UNDERLINE,
                5 | 6 => self.sgr |= BLINK,
                25 => self.sgr &= !BLINK,
                7 => self.sgr |= INVERSE,
                27 => self.sgr &= !INVERSE,
                8 => self.sgr |= HIDDEN,
                28 => self.sgr &= !HIDDEN,
                9 => self.sgr |= STRIKE,
                29 => self.sgr &= !STRIKE,
                30..=37 | 90..=97 => self.sgr |= FG,
                39 => self.sgr &= !FG,
                40..=47 | 100..=107 => self.sgr |= BG,
                49 => self.sgr &= !BG,
                38 | 48 => {
                    self.sgr |= if p == 38 { FG } else { BG };
                    // 38;5;n  |  38;2;r;g;b
                    match it.next() {
                        Some(5) => {
                            it.next();
                        }
                        Some(2) => {
                            it.next();
                            it.next();
                            it.next();
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        self.csi = params;
    }

    fn flush_run(&mut self, out: &mut Vec<u8>) {
        if self.run.is_empty() {
            return;
        }
        if self.eligible() {
            paint(self.rules.compiled(self.vendor), &self.run, out);
        } else {
            out.extend_from_slice(&self.run);
        }
        self.run.clear();
    }
}

fn paint(compiled: &rules::Compiled, text: &[u8], out: &mut Vec<u8>) {
    let Some(any) = &compiled.any else {
        out.extend_from_slice(text);
        return;
    };
    let mut last = 0;
    for m in any.find_iter(text) {
        let span = &text[m.start()..m.end()];
        if span.is_empty() {
            continue;
        }
        let Some((_, sgr)) = compiled.rules.iter().find(|(re, _)| re.is_match(span)) else {
            continue;
        };
        out.extend_from_slice(&text[last..m.start()]);
        out.extend_from_slice(sgr);
        out.extend_from_slice(span);
        out.extend_from_slice(b"\x1b[0m");
        last = m.end();
    }
    out.extend_from_slice(&text[last..]);
}

#[cfg(test)]
mod tests;
