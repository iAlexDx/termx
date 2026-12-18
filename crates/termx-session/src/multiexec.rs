//! Multi-Exec: antes de enviar lo mismo a varias sesiones, avisar de lo que puede salir
//! mal. Puro (sin I/O): la app le pasa el comando y el fingerprint de cada destino.
//!
//! Avisos:
//! * sesiones en **modo configuración** (lo que se envíe cambia la configuración);
//! * **fabricantes mezclados** y, peor, sesiones cuyo fabricante no entiende la sintaxis
//!   del comando (`display` en un Cisco, `show` en un Huawei);
//! * fabricante **desconocido** (no se puede comprobar nada);
//! * comando que **cambia la configuración** o **destructivo** (`reload`, `reset
//!   saved-configuration`, `request system reboot`…), con las reglas de `termx-risk`.

use serde::Serialize;
use termx_fingerprint::{ExecMode, Fingerprint, Vendor};
use termx_risk::{Risk, assess_risk};

/// Un destino de Multi-Exec: id de sesión (el de la app) y su último fingerprint.
#[derive(Debug, Clone, Copy)]
pub struct Destination<'a> {
    pub id: u32,
    pub fingerprint: &'a Fingerprint,
}

/// Aviso con código estable: la UI lo traduce.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "camelCase")]
pub enum Warning {
    /// Estas sesiones están en modo configuración.
    #[serde(rename_all = "camelCase")]
    ConfigMode { sessions: Vec<u32> },
    /// Los destinos son de varios fabricantes.
    #[serde(rename_all = "camelCase")]
    MixedVendors { vendors: Vec<Vendor> },
    /// El comando parece de otro fabricante para estas sesiones.
    #[serde(rename_all = "camelCase")]
    SyntaxMismatch { sessions: Vec<u32> },
    /// No se sabe qué equipo hay detrás de estas sesiones.
    #[serde(rename_all = "camelCase")]
    UnknownVendor { sessions: Vec<u32> },
    /// El comando cambia la configuración.
    ConfigCommand,
    /// El comando puede cortar servicio o borrar datos.
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assessment {
    pub risk: Risk,
    pub warnings: Vec<Warning>,
    /// `true` si la UI debe pedir confirmación antes de enviar.
    pub confirm: bool,
}

/// Fabricantes que entienden el primer verbo del comando, si es característico.
fn understood_by(command: &str) -> Option<&'static [Vendor]> {
    use Vendor::*;
    let line = command.trim_start();
    if line.starts_with('/') {
        return Some(&[MikroTik, Linux]);
    }
    let verb = line.split_whitespace().next()?.to_ascii_lowercase();
    Some(match verb.as_str() {
        "display" | "dis" | "disp" | "undo" | "system-view" | "sys" | "quit" | "return" => {
            &[Huawei, HpComware]
        }
        "show" | "sh" | "sho" => &[Cisco, HpAruba, Juniper, Nokia, Fortinet],
        "conf" | "configure" | "config" | "enable" | "en" | "write" | "wr" | "copy" | "no" => {
            &[Cisco, HpAruba, Juniper, Nokia, Fortinet]
        }
        "set" | "edit" | "commit" | "rollback" | "run" | "request" => &[Juniper, Fortinet, Nokia],
        "get" | "execute" | "exec" | "diagnose" | "diag" => &[Fortinet],
        "admin" | "environment" | "info" => &[Nokia],
        _ => return None,
    })
}

/// Evalúa un comando (puede tener varias líneas) para un conjunto de destinos.
/// `command` vacío = modo teclado espejo: solo se valoran los destinos.
pub fn assess(command: &str, destinations: &[Destination<'_>]) -> Assessment {
    let mut warnings = Vec::new();

    let ids = |pred: &dyn Fn(&Fingerprint) -> bool| -> Vec<u32> {
        destinations
            .iter()
            .filter(|d| pred(d.fingerprint))
            .map(|d| d.id)
            .collect()
    };

    let config = ids(&|f| f.mode == ExecMode::Config);
    if !config.is_empty() {
        warnings.push(Warning::ConfigMode { sessions: config });
    }

    let mut vendors: Vec<Vendor> = destinations
        .iter()
        .map(|d| d.fingerprint.vendor)
        .filter(|v| *v != Vendor::Unknown)
        .collect();
    vendors.sort_by_key(|v| format!("{v:?}"));
    vendors.dedup();
    if vendors.len() > 1 {
        warnings.push(Warning::MixedVendors { vendors });
    }

    let lines: Vec<&str> = command
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(first) = lines.first()
        && let Some(ok) = understood_by(first)
    {
        let wrong = ids(&|f| f.vendor != Vendor::Unknown && !ok.contains(&f.vendor));
        if !wrong.is_empty() {
            warnings.push(Warning::SyntaxMismatch { sessions: wrong });
        }
    }

    let unknown = ids(&|f| f.vendor == Vendor::Unknown);
    if !unknown.is_empty() {
        warnings.push(Warning::UnknownVendor { sessions: unknown });
    }

    let risk = assess_risk(&lines);
    match risk {
        Risk::Destructive => warnings.push(Warning::Destructive),
        Risk::Config => warnings.push(Warning::ConfigCommand),
        Risk::Low => {}
    }

    let confirm = warnings.iter().any(|w| {
        matches!(
            w,
            Warning::Destructive
                | Warning::ConfigCommand
                | Warning::SyntaxMismatch { .. }
                | Warning::ConfigMode { .. }
        )
    });
    Assessment {
        risk,
        warnings,
        confirm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(vendor: Vendor, mode: ExecMode) -> Fingerprint {
        Fingerprint {
            vendor,
            mode,
            ..Default::default()
        }
    }

    #[test]
    fn same_vendor_read_only_needs_no_confirmation() {
        let a = fp(Vendor::Cisco, ExecMode::Privileged);
        let b = fp(Vendor::Cisco, ExecMode::User);
        let r = assess(
            "show ip interface brief",
            &[
                Destination {
                    id: 1,
                    fingerprint: &a,
                },
                Destination {
                    id: 2,
                    fingerprint: &b,
                },
            ],
        );
        assert_eq!(r.risk, Risk::Low);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert!(!r.confirm);
    }

    #[test]
    fn mixed_vendors_config_mode_and_wrong_syntax() {
        let cisco = fp(Vendor::Cisco, ExecMode::Config);
        let huawei = fp(Vendor::Huawei, ExecMode::User);
        let unknown = fp(Vendor::Unknown, ExecMode::Unknown);
        let d = [
            Destination {
                id: 1,
                fingerprint: &cisco,
            },
            Destination {
                id: 2,
                fingerprint: &huawei,
            },
            Destination {
                id: 3,
                fingerprint: &unknown,
            },
        ];
        let r = assess("display interface brief", &d);
        assert_eq!(
            r.warnings,
            vec![
                Warning::ConfigMode { sessions: vec![1] },
                Warning::MixedVendors {
                    vendors: vec![Vendor::Cisco, Vendor::Huawei]
                },
                Warning::SyntaxMismatch { sessions: vec![1] },
                Warning::UnknownVendor { sessions: vec![3] },
            ]
        );
        assert!(r.confirm);
        let json = serde_json::to_string(&r.warnings[1]).unwrap();
        assert_eq!(
            json,
            r#"{"code":"mixedVendors","vendors":["cisco","huawei"]}"#
        );
    }

    #[test]
    fn destructive_and_config_commands() {
        let a = fp(Vendor::Juniper, ExecMode::User);
        let d = [Destination {
            id: 7,
            fingerprint: &a,
        }];
        let r = assess("request system reboot", &d);
        assert_eq!(r.risk, Risk::Destructive);
        assert!(r.warnings.contains(&Warning::Destructive));
        assert!(r.confirm);
        let r = assess("configure\nset system host-name X\ncommit", &d);
        assert_eq!(r.risk, Risk::Config);
        assert!(r.confirm);
        // Modo espejo de teclado: sin comando, solo cuentan los destinos.
        let r = assess("", &d);
        assert!(r.warnings.is_empty());
    }
}
