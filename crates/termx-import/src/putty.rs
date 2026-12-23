//! PuTTY: `.reg` exportado, `~/.putty/sessions` (Unix) y registro de Windows. Las tres
//! variantes son las mismas claves; los valores numéricos salen de `conf-enums.h` de PuTTY.

use std::collections::HashMap;
use std::path::Path;

use termx_profiles::{Protocol, ProxyKind, SerialSettings, Settings, TunnelKind, TunnelSpec};

use crate::{
    Draft, JumpSpec, Parsed, Result,
    access::{ProxySpec, auth, redact, set_proxy},
    non_empty, port_setting, split_user,
    ssh_config::glob,
    text::{bind_port, dest, percent_decode},
    warning,
};

/// Claves de una sesión; los números, ya en decimal.
type Values = HashMap<String, String>;

pub fn parse_reg(text: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut current: Option<(String, Values)> = None;
    // Los valores binarios siguen en la línea siguiente con `\`; ninguno nos interesa.
    for line in text.lines().map(str::trim) {
        if let Some(key) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            flush(&mut current, &mut out);
            current = key
                .rsplit_once('\\')
                .filter(|(parent, _)| parent.to_ascii_lowercase().ends_with("\\sessions"))
                .map(|(_, name)| (percent_decode(name), Values::new()));
            continue;
        }
        let Some((_, values)) = &mut current else {
            continue;
        };
        let Some((name, value)) = line.strip_prefix('"').and_then(|l| l.split_once("\"=")) else {
            continue;
        };
        let value = if let Some(hex) = value.strip_prefix("dword:") {
            u32::from_str_radix(hex.trim(), 16)
                .ok()
                .map(|n| n.to_string())
        } else {
            value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .map(unescape)
        };
        if let Some(v) = value {
            values.insert(name.into(), v);
        }
    }
    flush(&mut current, &mut out);
    settle(&mut out);
    out
}

/// Si `ProxyHost` es el título de una sesión, PuTTY usa su puerto e ignora `ProxyPort`.
fn settle(out: &mut Parsed) {
    let names: Vec<String> = out.drafts.iter().map(|d| d.name.clone()).collect();
    for j in out.drafts.iter_mut().flat_map(|d| &mut d.jumps) {
        if j.session.as_ref().is_some_and(|s| names.contains(s)) {
            j.port = None;
        }
    }
}

fn flush(current: &mut Option<(String, Values)>, out: &mut Parsed) {
    if let Some((name, values)) = current.take() {
        add(&name, &values, out);
    }
}

/// `\\` y `\"` de los `.reg`.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            chars.next().unwrap_or(c)
        } else {
            c
        });
    }
    out
}

pub fn parse_file(file_name: &str, text: &str, out: &mut Parsed) {
    let values = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.to_string()))
        .collect();
    add(&percent_decode(file_name), &values, out);
}

pub fn read_dir(dir: &Path) -> Result<Parsed> {
    let mut out = Parsed::default();
    let mut files: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    for f in files {
        let Ok(text) = crate::read_text(&f) else {
            continue;
        };
        if matches!(crate::sniff(&text), Some(crate::Format::PuttyFile)) {
            parse_file(&crate::file_name(&f), &text, &mut out);
        }
    }
    settle(&mut out);
    Ok(out)
}

#[cfg(windows)]
pub fn read_registry() -> Result<Parsed> {
    use winreg::enums::{HKEY_CURRENT_USER, REG_DWORD};
    use winreg::types::FromRegValue;
    let mut out = Parsed::default();
    let sessions = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\SimonTatham\\PuTTY\\Sessions")?;
    for name in sessions.enum_keys().flatten() {
        let Ok(key) = sessions.open_subkey(&name) else {
            continue;
        };
        let values = key
            .enum_values()
            .flatten()
            .filter_map(|(k, v)| {
                let text = if v.vtype == REG_DWORD {
                    u32::from_reg_value(&v).ok()?.to_string()
                } else {
                    String::from_reg_value(&v).ok()?
                };
                Some((k, text))
            })
            .collect();
        add(&percent_decode(&name), &values, &mut out);
    }
    settle(&mut out);
    Ok(out)
}

#[cfg(not(windows))]
pub fn read_registry() -> Result<Parsed> {
    Err(crate::ImportError::Unknown)
}

fn add(name: &str, v: &Values, out: &mut Parsed) {
    if name == "Default Settings" {
        return;
    }
    let get = |k: &str| v.get(k).and_then(|s| non_empty(s));
    let num = |k: &str| get(k).and_then(|s| s.parse::<u32>().ok());
    let mut warnings = Vec::new();
    let protocol = match get("Protocol").as_deref() {
        None | Some("ssh") => Protocol::Ssh,
        Some("telnet") => Protocol::Telnet,
        Some("serial") => Protocol::Serial,
        Some(other) => return out.skip(other),
    };
    if protocol == Protocol::Serial {
        let serial = SerialSettings {
            port: get("SerialLine").unwrap_or_default(),
            baud_rate: num("SerialSpeed").unwrap_or(9600),
            data_bits: num("SerialDataBits").unwrap_or(8) as u8,
            parity: match num("SerialParity") {
                Some(1) => "odd",
                Some(2) => "even",
                Some(n @ (3 | 4)) => {
                    let p = if n == 3 { "mark" } else { "space" };
                    warnings.push(warning("serialParity", p));
                    "none"
                }
                _ => "none",
            }
            .into(),
            // En medios bits: 2 = 1, 3 = 1,5, 4 = 2.
            stop_bits: if num("SerialStopHalfbits").unwrap_or(2) > 2 {
                2
            } else {
                1
            },
            flow_control: match num("SerialFlowControl") {
                Some(0) => "none",
                Some(2 | 3) => "hardware",
                _ => "software",
            }
            .into(),
        };
        out.drafts.push(Draft {
            name: name.into(),
            settings: Settings {
                protocol: Some(protocol),
                serial: Some(serial),
                ..Default::default()
            },
            warnings,
            ..Default::default()
        });
        return;
    }

    let (host, user) = split_user(&get("HostName").unwrap_or_default(), get("UserName"));
    let port = num("PortNumber").and_then(|p| u16::try_from(p).ok());
    let mut settings = Settings {
        protocol: Some(protocol),
        host: Some(host),
        port: port_setting(port, protocol),
        username: user,
        keepalive_secs: num("PingIntervalSecs")
            .map(|s| s + num("PingInterval").unwrap_or(0) * 60)
            .filter(|s| *s > 0),
        ..Default::default()
    };
    let mut jumps = Vec::new();
    match num("ProxyMethod").unwrap_or(0) {
        0 => {}
        // Destinos que PuTTY conecta sin pasar por el proxy: `*.lab, 10.1.*`.
        _ if get("ProxyExcludeList").is_some_and(|list| {
            let host = settings.host.as_deref().unwrap_or_default();
            list.split([',', ' '])
                .any(|p| !p.is_empty() && glob(p, host))
        }) => {}
        // SSH como proxy: `ProxyHost` puede ser también el nombre de una sesión guardada.
        6 if protocol == Protocol::Ssh => {
            let raw = get("ProxyHost").unwrap_or_default();
            let (host, user) = split_user(&raw, get("ProxyUsername"));
            jumps.push(JumpSpec {
                session: Some(raw),
                host,
                port: num("ProxyPort").and_then(|p| u16::try_from(p).ok()),
                user,
                key: None,
            });
        }
        5 if protocol == Protocol::Ssh => {
            let cmd = get("ProxyTelnetCommand").unwrap_or_default();
            match plink(&cmd) {
                Some(j) => jumps.push(j),
                None => warnings.push(warning("proxy", redact(&cmd))),
            }
        }
        n => {
            let kind = match n {
                1 => "SOCKS4",
                2 => "SOCKS5",
                3 => "HTTP",
                4 => "Telnet",
                5 => "Local",
                _ => "SSH",
            };
            let host = get("ProxyHost").unwrap_or_default();
            let port = num("ProxyPort").unwrap_or(0);
            let detail = format!("{kind} {host}:{port}");
            let spec = ProxySpec {
                kind: match n {
                    2 => Some(ProxyKind::Socks5),
                    3 => Some(ProxyKind::Http),
                    _ => None,
                },
                host,
                port: u16::try_from(port).unwrap_or(0),
                user: get("ProxyUsername"),
            };
            set_proxy(&mut settings, &mut warnings, spec, detail);
        }
    }
    if protocol == Protocol::Ssh {
        let certificate = get("DetachedCertificate");
        settings.auth = auth(get("PublicKeyFile"), certificate, None, &mut warnings);
        if num("SshProt") == Some(0) {
            warnings.push(warning("ssh1", ""));
        }
        if num("AgentFwd") == Some(1) {
            warnings.push(warning("agentForward", ""));
        }
        if let Some(c) = get("RemoteCommand") {
            warnings.push(warning("remoteCommand", c));
        }
        let mut tunnels = Vec::new();
        for t in split_map(&get("PortForwardings").unwrap_or_default()) {
            match tunnel(&t) {
                Some(spec) => tunnels.push(spec),
                None => warnings.push(warning("tunnel", t)),
            }
        }
        settings.tunnels = (!tunnels.is_empty()).then_some(tunnels);
    }
    out.drafts.push(Draft {
        name: name.into(),
        settings,
        jumps,
        warnings,
        ..Default::default()
    });
}

/// Bastión con el comando de proxy de siempre: `plink -load sesión -nc %host:%port` o
/// `plink usuario@host -P 22 -nc %host:%port`. Cualquier otra cosa, `None`.
fn plink(cmd: &str) -> Option<JumpSpec> {
    let words = crate::text::words(cmd);
    let program = words.first()?.rsplit(['/', '\\']).next()?;
    if !matches!(program.to_ascii_lowercase().as_str(), "plink" | "plink.exe") {
        return None;
    }
    let mut spec = JumpSpec::default();
    let mut forwards = false;
    let mut it = words[1..].iter();
    while let Some(w) = it.next() {
        match w.as_str() {
            "-nc" => forwards = it.next()? == "%host:%port",
            "-load" => spec.session = Some(it.next()?.clone()),
            "-P" => spec.port = Some(it.next()?.parse().ok()?),
            "-l" => spec.user = Some(it.next()?.clone()),
            "-i" => spec.key = Some(it.next()?.clone()),
            "-pw" | "-pwfile" => {
                it.next()?;
            }
            "-v" | "-batch" | "-agent" | "-noagent" | "-ssh" | "-2" | "-a" | "-x" | "-T" => {}
            w if w.starts_with('-') || !spec.host.is_empty() => return None,
            w => (spec.host, spec.user) = split_user(w, spec.user.take()),
        }
    }
    if spec.session.is_none() {
        // plink también admite el nombre de una sesión guardada como host.
        spec.session = non_empty(&spec.host);
    }
    (forwards && spec.session.is_some()).then_some(spec)
}

/// Lista separada por comas; `\` escapa comas e iguales.
fn split_map(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.last_mut().unwrap().extend(chars.next()),
            ',' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out.retain(|x| !x.is_empty());
    out
}

/// `L8080=10.0.0.1:80`, `4R9000=…`, `D1080=`; con `ip:` delante del puerto si no es local.
fn tunnel(s: &str) -> Option<TunnelSpec> {
    let (left, right) = s.split_once('=').unwrap_or((s, ""));
    let left = left.trim_start_matches(['4', '6']);
    let kind = match left.chars().next()? {
        'L' => TunnelKind::Local,
        'R' => TunnelKind::Remote,
        'D' => TunnelKind::Dynamic,
        _ => return None,
    };
    let (bind_addr, bind_port) = bind_port(&left[1..])?;
    let (dest_host, dest_port) = if kind == TunnelKind::Dynamic {
        (String::new(), 0)
    } else {
        dest(right)?
    };
    let spec = TunnelSpec {
        kind,
        bind_addr,
        bind_port,
        dest_host,
        dest_port,
    };
    spec.validate().ok().map(|()| spec)
}
