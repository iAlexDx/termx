//! Clasificación local de riesgo de los comandos sugeridos. No depende del modelo:
//! un LLM no decide si algo es peligroso.

use std::sync::LazyLock;

use regex::RegexSet;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    /// Cambia configuración: requiere confirmación visual.
    Config,
    /// Puede cortar servicio o borrar datos: doble confirmación.
    Destructive,
}

static DESTRUCTIVE: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"(?i)^\s*(reload|reboot|write erase|erase\s|format\s|delete\s)",
        r"(?i)^\s*reset saved-configuration",
        r"(?i)^\s*request system (reboot|halt|power-off|zeroize)",
        r"(?i)^\s*/system (reboot|reset-configuration)",
        r"(?i)^\s*execute (reboot|factoryreset|shutdown|formatlogdisk)",
        r"(?i)^\s*admin (reboot|clear)",
        r"(?i)^\s*(shutdown|undo\s+.*|no\s+(router|interface|vlan)\b.*)$",
        r"(?i)\brm\s+-[a-z]*r[a-z]*f|\bmkfs\b|\bdd\s+if=",
    ])
    .expect("regex de riesgo válidas")
});

static CONFIG: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new([
        r"(?i)^\s*(conf(igure)?(\s+t(erminal)?)?|system-view|edit\s|set\s|delete\s|config\s)",
        r"(?i)^\s*(commit|save|write( memory)?|copy run)",
        r"(?i)^\s*/\S+\s+(add|set|remove)\b",
    ])
    .expect("regex de config válidas")
});

pub fn assess_risk<S: AsRef<str>>(commands: &[S]) -> Risk {
    let mut risk = Risk::Low;
    for c in commands {
        let c = c.as_ref();
        if DESTRUCTIVE.is_match(c) {
            return Risk::Destructive;
        }
        if CONFIG.is_match(c) {
            risk = Risk::Config;
        }
    }
    risk
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies() {
        assert_eq!(assess_risk(&["show ip interface brief"]), Risk::Low);
        assert_eq!(
            assess_risk(&["system-view", "interface Vlanif10"]),
            Risk::Config
        );
        assert_eq!(
            assess_risk(&["configure terminal", "reload"]),
            Risk::Destructive
        );
        assert_eq!(
            assess_risk(&["/system reset-configuration"]),
            Risk::Destructive
        );
    }
}
