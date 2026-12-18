//! Reglas de resaltado: las de serie y las del usuario, y su compilación.

use std::sync::OnceLock;

use regex::bytes::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use termx_fingerprint::Vendor;

/// Colores ANSI de 16 tonos: el tema del terminal decide el tono exacto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Color {
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    Gray,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
}

impl Color {
    pub const ALL: [Color; 14] = [
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::White,
        Color::Gray,
        Color::BrightRed,
        Color::BrightGreen,
        Color::BrightYellow,
        Color::BrightBlue,
        Color::BrightMagenta,
        Color::BrightCyan,
    ];

    fn sgr(self) -> u8 {
        match self {
            Color::Red => 31,
            Color::Green => 32,
            Color::Yellow => 33,
            Color::Blue => 34,
            Color::Magenta => 35,
            Color::Cyan => 36,
            Color::White => 37,
            Color::Gray => 90,
            Color::BrightRed => 91,
            Color::BrightGreen => 92,
            Color::BrightYellow => 93,
            Color::BrightBlue => 94,
            Color::BrightMagenta => 95,
            Color::BrightCyan => 96,
        }
    }
}

/// Una regla: expresión regular → color.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// `builtin.*` para las de serie; aleatorio para las del usuario.
    pub id: String,
    /// Nombre visible. En las de serie la UI lo traduce a partir del id.
    pub name: String,
    /// Sintaxis del crate `regex` (sin retroceso: tiempo lineal garantizado).
    pub pattern: String,
    pub color: Color,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub ignore_case: bool,
    /// Vacío = todos los fabricantes.
    #[serde(default)]
    pub vendors: Vec<Vendor>,
}

impl Rule {
    pub fn is_builtin(&self) -> bool {
        self.id.starts_with("builtin.")
    }

    pub fn applies_to(&self, vendor: Vendor) -> bool {
        self.vendors.is_empty() || self.vendors.contains(&vendor)
    }

    pub(crate) fn sgr(&self) -> Vec<u8> {
        let code = self.color.sgr();
        if self.bold {
            format!("\x1b[1;{code}m").into_bytes()
        } else {
            format!("\x1b[{code}m").into_bytes()
        }
    }

    fn source(&self) -> String {
        if self.ignore_case {
            format!("(?i:{})", self.pattern)
        } else {
            format!("(?:{})", self.pattern)
        }
    }
}

const BUILTIN: &[(&str, &str, Color, bool, bool, &str)] = &[
    // (id, nombre, color, negrita, sin mayúsculas, patrón)
    (
        "builtin.errorLine",
        "Líneas de error",
        Color::BrightRed,
        true,
        false,
        r"^\s*(?:(?:ERROR: )?% ?(?:Invalid input|Incomplete command|Ambiguous command|Unknown command|Unrecognized command|Wrong parameter|Too many parameters|Bad mask|Error)[^\r\n]*|Error:[^\r\n]*|ERROR:[^\r\n]*|syntax error[^\r\n]*|unknown command\.|error: [^\r\n]*|MINOR: [^\r\n]*|MAJOR: [^\r\n]*|CRITICAL: [^\r\n]*|bad command name[^\r\n]*|failure: [^\r\n]*|Command fail\.[^\r\n]*|command parse error[^\r\n]*|Invalid input: [^\r\n]*|[\w.\-]+: command not found)$",
    ),
    (
        "builtin.warningLine",
        "Líneas de aviso",
        Color::Yellow,
        false,
        false,
        r"^\s*(?:Warning:|WARNING:|% ?Warning|Warn:)[^\r\n]*$",
    ),
    (
        "builtin.syslogCritical",
        "Syslog crítico (0–3)",
        Color::BrightRed,
        false,
        false,
        r"%[A-Z][A-Z0-9_]*-[0-3]-[A-Z0-9_]+",
    ),
    (
        "builtin.syslogWarning",
        "Syslog aviso (4)",
        Color::Yellow,
        false,
        false,
        r"%[A-Z][A-Z0-9_]*-4-[A-Z0-9_]+",
    ),
    (
        "builtin.syslogInfo",
        "Syslog informativo (5–7)",
        Color::Cyan,
        false,
        false,
        r"%[A-Z][A-Z0-9_]*-[5-7]-[A-Z0-9_]+",
    ),
    (
        "builtin.stateBad",
        "Estados malos (down, err-disabled…)",
        Color::Red,
        false,
        true,
        r"\b(?:administratively down|down|err-disabled|errdisabled?|notconnect|not connected|failed|failure|denied|deny|rejected|unreachable|timeout|timed out|shutdown|offline|critical|alarm|disabled)\b",
    ),
    (
        "builtin.stateWarn",
        "Estados intermedios (standby, blocking…)",
        Color::Yellow,
        false,
        true,
        r"\b(?:warning|standby|blocking|learning|listening|init|idle|half-duplex|degraded|pending|testing|dormant)\b",
    ),
    (
        "builtin.stateGood",
        "Estados buenos (up, established…)",
        Color::Green,
        false,
        true,
        r"\b(?:up|connected|established|active|enabled|running|ok|full|forwarding|permit|successful|success|online|reachable|ready|commit complete)\b",
    ),
    (
        "builtin.ipv4",
        "Direcciones IPv4",
        Color::BrightCyan,
        false,
        false,
        r"\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?:/(?:3[0-2]|[12]?\d))?\b",
    ),
    (
        "builtin.ipv6",
        "Direcciones IPv6",
        Color::BrightCyan,
        false,
        true,
        r"\b(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}\b|\b(?:[0-9a-f]{1,4}:){1,6}:(?:[0-9a-f]{1,4}(?::[0-9a-f]{1,4})*)?(?:/\d{1,3})?|::1\b",
    ),
    (
        "builtin.mac",
        "Direcciones MAC",
        Color::Magenta,
        false,
        true,
        r"\b(?:[0-9a-f]{2}(?::[0-9a-f]{2}){5}|[0-9a-f]{2}(?:-[0-9a-f]{2}){5}|[0-9a-f]{4}\.[0-9a-f]{4}\.[0-9a-f]{4}|[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4})\b",
    ),
    (
        "builtin.interface",
        "Nombres de interfaz",
        Color::BrightBlue,
        false,
        false,
        r"\b(?:(?:Hundred|Forty|TwentyFive|Ten|Ten-)?GigabitEthernet|HundredGigE|FortyGigE|TwentyFiveGigE|TenGigE|FastEthernet|Ethernet|XGigabitEthernet|MEth|Eth-Trunk|Bridge-Aggregation|Route-Aggregation|Port-channel|Vlan-interface|Vlanif|Vlan|Loopback|LoopBack|Tunnel|Gi|Te|Fa|Fo|Hu|Twe|Eth|Po|Lo|GE|XGE|ge-|xe-|et-|ae|irb|lo|sfp-sfpplus|ether|bridge|bond)\d+(?:/\d+)*(?:[.:]\d+)?\b",
    ),
];

/// Reglas de serie, en orden de prioridad (si dos coinciden en el mismo sitio, gana la primera).
pub fn builtin_rules() -> Vec<Rule> {
    BUILTIN
        .iter()
        .map(|&(id, name, color, bold, ignore_case, pattern)| Rule {
            id: id.into(),
            name: name.into(),
            pattern: pattern.into(),
            color,
            bold,
            ignore_case,
            vendors: Vec::new(),
        })
        .collect()
}

/// Por qué no vale el patrón de una regla.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("el patrón está vacío")]
    Empty,
    #[error("el patrón coincide con el texto vacío")]
    MatchesEmpty,
    #[error("expresión regular no válida: {0}")]
    Invalid(String),
}

const SIZE_LIMIT: usize = 2 << 20;

/// Compila un patrón suelto con los mismos límites que el conjunto completo.
pub fn validate_pattern(pattern: &str, ignore_case: bool) -> Result<(), PatternError> {
    if pattern.trim().is_empty() {
        return Err(PatternError::Empty);
    }
    let re = RegexBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .size_limit(SIZE_LIMIT)
        .build()
        .map_err(|e| PatternError::Invalid(short_error(&e)))?;
    if re.is_match(b"") {
        return Err(PatternError::MatchesEmpty);
    }
    Ok(())
}

fn short_error(e: &regex::Error) -> String {
    e.to_string()
        .lines()
        .rfind(|l| l.starts_with("error:"))
        .map(|l| l.trim_start_matches("error:").trim().to_string())
        .unwrap_or_else(|| e.to_string())
}

/// Reglas de un fabricante en una sola regex (alternancia, la primera gana) y cada
/// regla anclada para saber cuál coincidió.
pub(crate) struct Compiled {
    pub any: Option<Regex>,
    pub rules: Vec<(Regex, Vec<u8>)>,
}

const VENDORS: [Vendor; 10] = [
    Vendor::Unknown,
    Vendor::Linux,
    Vendor::Cisco,
    Vendor::Huawei,
    Vendor::HpComware,
    Vendor::HpAruba,
    Vendor::Juniper,
    Vendor::Nokia,
    Vendor::MikroTik,
    Vendor::Fortinet,
];

/// Reglas activas, listas para usar. Se comparte entre sesiones (`Arc`) y compila
/// por fabricante la primera vez que hace falta.
pub struct RuleSet {
    rules: Vec<Rule>,
    per_vendor: [OnceLock<Compiled>; 10],
}

impl std::fmt::Debug for RuleSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuleSet")
            .field("rules", &self.rules.len())
            .finish()
    }
}

impl RuleSet {
    /// Las reglas que no compilan se descartan (ya se validan al guardarlas).
    pub fn new(rules: Vec<Rule>) -> Self {
        let rules = rules
            .into_iter()
            .filter(|r| validate_pattern(&r.pattern, r.ignore_case).is_ok())
            .collect();
        Self {
            rules,
            per_vendor: Default::default(),
        }
    }

    pub fn empty() -> Self {
        Self::new(Vec::new())
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub(crate) fn compiled(&self, vendor: Vendor) -> &Compiled {
        let i = VENDORS.iter().position(|v| *v == vendor).unwrap_or(0);
        self.per_vendor[i].get_or_init(|| {
            let mine: Vec<&Rule> = self.rules.iter().filter(|r| r.applies_to(vendor)).collect();
            let any = (!mine.is_empty())
                .then(|| {
                    let alt = mine
                        .iter()
                        .map(|r| r.source())
                        .collect::<Vec<_>>()
                        .join("|");
                    RegexBuilder::new(&alt)
                        .multi_line(false)
                        .size_limit(SIZE_LIMIT * 8)
                        .build()
                        .ok()
                })
                .flatten();
            let rules = mine
                .iter()
                .filter_map(|r| {
                    let anchored = format!("^{}$", r.source());
                    Regex::new(&anchored).ok().map(|re| (re, r.sgr()))
                })
                .collect();
            Compiled { any, rules }
        })
    }
}
