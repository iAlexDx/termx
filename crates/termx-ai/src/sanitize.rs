//! Sanitización del contexto antes de enviarlo a cualquier proveedor.
//! Para proveedores locales es higiene; para futuros proveedores externos es obligatoria.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

pub trait Sanitizer: Send + Sync {
    fn sanitize<'a>(&self, line: &'a str) -> Cow<'a, str>;
}

/// Oculta secretos típicos de configuraciones de red y shells.
#[derive(Debug, Default, Clone, Copy)]
pub struct RedactingSanitizer;

static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // Huawei/Comware: password cipher xxx | local-user x password irreversible-cipher xxx
        r"(?i)\b(cipher|irreversible-cipher|simple)\s+\S+",
        // Cisco/Aruba: enable secret 5 xxx | password 7 xxx | snmp-server community xxx
        r"(?i)\b(secret|password|community|key-string|pre-shared-key|auth-key)(\s+\d)?\s+\S+",
        // Junos: encrypted-password "$6$..." | secret "$9$..."
        r#"(?i)\b(encrypted-password|authentication-key)\s+"?[^"\s;]+"?"#,
        // FortiOS: set passwd ENC xxx | set psksecret ENC xxx
        r"(?i)\bset\s+(passwd|psksecret|password)\s+(ENC\s+)?\S+",
        // Llaves privadas y tokens
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r"(?i)\b(api[_-]?key|token|bearer)\s*[:=]\s*\S+",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("regex de sanitización válida"))
    .collect()
});

impl Sanitizer for RedactingSanitizer {
    fn sanitize<'a>(&self, line: &'a str) -> Cow<'a, str> {
        let mut out = Cow::Borrowed(line);
        for re in SECRET_PATTERNS.iter() {
            if re.is_match(&out) {
                out = Cow::Owned(re.replace_all(&out, "$1 <redacted>").into_owned());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_vendor_secrets() {
        let s = RedactingSanitizer;
        assert_eq!(
            s.sanitize("enable secret 5 $1$abc"),
            "enable secret <redacted>"
        );
        assert!(
            !s.sanitize("local-user admin password irreversible-cipher $1a$xyz")
                .contains("$1a$xyz")
        );
        assert!(!s.sanitize("set passwd ENC SH2abcdef").contains("SH2abcdef"));
        assert_eq!(
            s.sanitize("show ip interface brief"),
            "show ip interface brief"
        );
    }
}
