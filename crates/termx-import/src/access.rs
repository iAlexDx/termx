//! Proxy, agente y certificado: lo común a todos los clientes.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Digest, Sha256};
use termx_profiles::{AuthSetting, ProxyKind, ProxySetting, Settings};

use crate::{Warning, text::home, warning};

/// Un proxy tal como lo escribe el origen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProxySpec {
    /// `None` = de un tipo que TermX no tiene (SOCKS4, Telnet…).
    pub kind: Option<ProxyKind>,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
}

/// Pone el proxy en la sesión. Si TermX no lo admite o está incompleto, avisa con `detail`:
/// un proxy inválido haría fallar toda la importación.
pub fn set_proxy(
    settings: &mut Settings,
    warnings: &mut Vec<Warning>,
    spec: ProxySpec,
    detail: impl Into<String>,
) {
    let host = spec.host.trim();
    let Some(kind) = spec
        .kind
        .filter(|_| !host.is_empty() && !host.contains(char::is_whitespace) && spec.port != 0)
    else {
        warnings.push(warning("proxy", detail));
        return;
    };
    settings.proxy = Some(ProxySetting {
        kind,
        host: host.into(),
        port: spec.port,
        credential_id: None,
    });
    if let Some(user) = spec.user {
        warnings.push(warning("proxyAuth", user));
    }
}

/// Autenticación a partir de la llave, el certificado y el agente del origen.
/// `agent`: `None` = no se nombra; `Some(None)` = el del sistema.
pub fn auth(
    key: Option<String>,
    certificate: Option<String>,
    agent: Option<Option<String>>,
    warnings: &mut Vec<Warning>,
) -> Option<AuthSetting> {
    match key {
        // Una llave pública solo sirve para elegir cuál de las del agente usar.
        Some(k) if k.to_ascii_lowercase().ends_with(".pub") => {
            let fingerprint = public_fingerprint(&k);
            if fingerprint.is_none() {
                warnings.push(warning("agentKey", k));
            }
            unused_certificate(certificate, warnings);
            Some(AuthSetting::Agent {
                socket: agent.flatten(),
                fingerprint,
            })
        }
        Some(path) => {
            if let Some(socket) = agent {
                warnings.push(warning("agent", socket.unwrap_or_default()));
            }
            Some(AuthSetting::KeyFile {
                path,
                passphrase_credential_id: None,
                certificate_path: certificate,
            })
        }
        None => {
            unused_certificate(certificate, warnings);
            agent.map(|socket| AuthSetting::Agent {
                socket,
                fingerprint: None,
            })
        }
    }
}

fn unused_certificate(certificate: Option<String>, warnings: &mut Vec<Warning>) {
    if let Some(c) = certificate {
        warnings.push(warning("certificate", c));
    }
}

/// Huella `SHA256:…` de una llave pública en formato OpenSSH o RFC 4716 (PuTTYgen).
fn public_fingerprint(path: &str) -> Option<String> {
    let file = match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => home()?.join(rest),
        None => PathBuf::from(path),
    };
    let text = crate::read_text(&file).ok()?;
    let encoded = if text.trim_start().starts_with("---- BEGIN SSH2 PUBLIC KEY") {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("----") && !l.contains(':'))
            .collect::<String>()
    } else {
        let mut words = text.split_whitespace();
        let algorithm = words.next()?;
        if algorithm.contains("-cert-") {
            return None; // La huella de un certificado no es la de su llave.
        }
        words.next()?.to_string()
    };
    let blob = STANDARD.decode(encoded).ok().filter(|b| b.len() > 4)?;
    Some(format!(
        "SHA256:{}",
        STANDARD_NO_PAD.encode(Sha256::digest(&blob))
    ))
}

/// Un comando de proxy para enseñarlo en un aviso, sin las contraseñas que lleve.
pub fn redact(command: &str) -> String {
    let mut hide = false;
    let words: Vec<String> = command
        .split_whitespace()
        .map(|w| {
            if std::mem::take(&mut hide) {
                return "***".into();
            }
            hide = matches!(w, "-pw" | "--proxy-auth");
            if w.starts_with("--proxy-auth=") {
                return "--proxy-auth=***".into();
            }
            match (w.find("://"), w.rfind('@')) {
                (Some(a), Some(b)) if a < b => format!("{}***{}", &w[..a + 3], &w[b..]),
                _ => w.into(),
            }
        })
        .collect();
    words.join(" ")
}
