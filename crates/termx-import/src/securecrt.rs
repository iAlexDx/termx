//! SecureCRT: XML de "Tools → Export Settings", y los `.ini` de `Config/Sessions`.
//! Los `.ini` escriben `S:"Hostname"=…` y `D:"[SSH2] Port"=00000016` (hexadecimal); el XML
//! usa los mismos nombres con números decimales. Las contraseñas (`Password V2`) no se leen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use termx_profiles::{Protocol, ProxyKind, SerialSettings, Settings};

use crate::{
    Draft, ImportError, JumpSpec, Parsed, Result,
    access::{ProxySpec, set_proxy},
    key_file, non_empty, port_setting, split_user, warning,
};

/// Opciones de una sesión; los números, en decimal; las listas, unidas con `\n`.
type Values = HashMap<String, String>;

/// Proxies que SecureCRT guarda aparte ("Firewalls"), por nombre; la sesión solo dice cuál usa.
pub type Firewalls = HashMap<String, Values>;

pub fn parse_xml(text: &str) -> Result<Parsed> {
    let doc = roxmltree::Document::parse(text).map_err(|e| ImportError::Corrupt(e.to_string()))?;
    let mut out = Parsed::default();
    let section = |name: &str| {
        doc.root_element()
            .children()
            .find(|n| n.has_tag_name("key") && n.attribute("name") == Some(name))
    };
    let firewalls: Firewalls = section("Firewalls")
        .into_iter()
        .flat_map(|n| n.children().filter(|k| k.has_tag_name("key")))
        .filter_map(|k| Some((k.attribute("name")?.to_string(), xml_values(k))))
        .collect();
    let sessions = section("Sessions").ok_or(ImportError::Empty)?;
    walk(sessions, &mut Vec::new(), &firewalls, &mut out);
    Ok(out)
}

fn xml_values(key: roxmltree::Node<'_, '_>) -> Values {
    key.children()
        .filter(|n| n.is_element() && !n.has_tag_name("key"))
        .filter_map(|n| {
            let items: Vec<&str> = n
                .children()
                .filter(|c| c.is_element())
                .filter_map(|c| c.text())
                .collect();
            let value = if n.has_tag_name("array") {
                items.join("\n")
            } else {
                n.text().unwrap_or_default().to_string()
            };
            Some((n.attribute("name")?.to_string(), value))
        })
        .collect()
}

fn walk(
    node: roxmltree::Node<'_, '_>,
    folder: &mut Vec<String>,
    firewalls: &Firewalls,
    out: &mut Parsed,
) {
    for key in node.children().filter(|n| n.has_tag_name("key")) {
        let name = key.attribute("name").unwrap_or_default();
        let values = xml_values(key);
        if values.contains_key("Hostname") || values.contains_key("Protocol Name") {
            add(name, folder.clone(), &values, firewalls, out);
        } else {
            folder.push(name.into());
            walk(key, folder, firewalls, out);
            folder.pop();
        }
    }
}

/// `Config` (tiene `Sessions` dentro) o la propia carpeta `Sessions`.
pub fn sessions_root(dir: &Path) -> Option<PathBuf> {
    let inner = dir.join("Sessions");
    if inner.is_dir() {
        return Some(inner);
    }
    has_session(dir, 0).then(|| dir.to_path_buf())
}

const MAX_DEPTH: usize = 32;

fn has_session(dir: &Path, depth: usize) -> bool {
    let (dirs, files) = entries(dir);
    files.iter().any(|f| {
        crate::read_text(f)
            .is_ok_and(|t| matches!(crate::sniff(&t), Some(crate::Format::SecureCrtIni)))
    }) || (depth < MAX_DEPTH && dirs.iter().any(|d| has_session(d, depth + 1)))
}

/// Subcarpetas y `.ini` ordenados. Los enlaces simbólicos a carpetas no se siguen.
fn entries(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            dirs.push(path);
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("ini"))
        {
            files.push(path);
        }
    }
    dirs.sort();
    files.sort();
    (dirs, files)
}

pub fn read_dir(root: &Path) -> Result<Parsed> {
    let mut out = Parsed::default();
    let firewalls = read_firewalls(root);
    read_folder(root, &mut Vec::new(), &firewalls, &mut out);
    Ok(out)
}

/// `Config/Firewalls/*.ini`, junto a la carpeta `Sessions`.
fn read_firewalls(sessions: &Path) -> Firewalls {
    let Some(config) = sessions.parent() else {
        return Firewalls::new();
    };
    let (_, files) = entries(&config.join("Firewalls"));
    files
        .iter()
        .filter_map(|f| Some((crate::file_stem(f), ini_values(&crate::read_text(f).ok()?))))
        .collect()
}

/// Los de la configuración a la que pertenece un `.ini` suelto, si está en su sitio.
pub fn firewalls_near(session: &Path) -> Firewalls {
    session
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "Sessions"))
        .map(read_firewalls)
        .unwrap_or_default()
}

fn read_folder(dir: &Path, folder: &mut Vec<String>, firewalls: &Firewalls, out: &mut Parsed) {
    let (dirs, files) = entries(dir);
    for f in files {
        let name = crate::file_stem(&f);
        if name.starts_with("__") {
            continue; // __FolderData__.ini
        }
        if let Ok(text) = crate::read_text(&f) {
            parse_ini(&name, folder.clone(), &text, firewalls, out);
        }
    }
    if folder.len() < MAX_DEPTH {
        for d in dirs {
            folder.push(crate::file_name(&d));
            read_folder(&d, folder, firewalls, out);
            folder.pop();
        }
    }
}

pub fn parse_ini(
    name: &str,
    folder: Vec<String>,
    text: &str,
    firewalls: &Firewalls,
    out: &mut Parsed,
) {
    add(name, folder, &ini_values(text), firewalls, out);
}

fn ini_values(text: &str) -> Values {
    let mut values = Values::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((kind, rest)) = line.split_once(":\"") else {
            continue;
        };
        let Some((key, value)) = rest.split_once("\"=") else {
            continue;
        };
        let value = match kind.trim() {
            "S" => value.trim_end().to_string(),
            "D" => match u32::from_str_radix(value.trim(), 16) {
                Ok(n) => n.to_string(),
                Err(_) => continue,
            },
            // Lista: número de líneas en hexadecimal y después las líneas, con sangría.
            "Z" => {
                let n = usize::from_str_radix(value.trim(), 16).unwrap_or(0);
                let items: Vec<&str> = lines
                    .by_ref()
                    .take(n)
                    .map(|l| l.strip_prefix(' ').unwrap_or(l).trim_end())
                    .collect();
                items.join("\n")
            }
            _ => continue,
        };
        values.insert(key.into(), value);
    }
    values
}

/// VanDyke no documenta el formato. El tipo se guarda como `SOCKSv5`, `HTTP` o
/// `HTTP_BASICAUTH`; se admite también el texto del diálogo (`SOCKS version 5 (…)`).
fn proxy_spec(v: &Values) -> ProxySpec {
    let get = |k: &str| v.get(k).and_then(|s| non_empty(s));
    let kind = get("Firewall Type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let http = kind.starts_with("http");
    ProxySpec {
        kind: if http {
            Some(ProxyKind::Http)
        } else if kind.starts_with("socks") && kind.contains('5') {
            Some(ProxyKind::Socks5)
        } else {
            None
        },
        host: get("Firewall Address").unwrap_or_default(),
        port: get("Firewall Port")
            .and_then(|p| p.parse().ok())
            .unwrap_or(0),
        // Al cambiar de tipo, SecureCRT puede dejar guardado el usuario del anterior.
        user: get("Firewall User").filter(|_| !http || kind.contains("basic")),
    }
}

fn add(name: &str, folder: Vec<String>, v: &Values, firewalls: &Firewalls, out: &mut Parsed) {
    if folder.is_empty() && name.starts_with("Default") {
        return; // Plantillas: Default, Default_LocalShell, Default_RDP
    }
    let get = |k: &str| v.get(k).and_then(|s| non_empty(s));
    let num = |k: &str| get(k).and_then(|s| s.parse::<u32>().ok());
    let port = |k: &str| num(k).and_then(|p| u16::try_from(p).ok());
    let mut warnings = Vec::new();
    let proto_name = get("Protocol Name").unwrap_or_else(|| "SSH2".into());
    let protocol = match proto_name.as_str() {
        "SSH2" => Protocol::Ssh,
        "SSH1" => {
            warnings.push(warning("ssh1", ""));
            Protocol::Ssh
        }
        "Telnet" => Protocol::Telnet,
        "Serial" => Protocol::Serial,
        other => return out.skip(other),
    };
    let notes = get("Description").unwrap_or_default();
    if protocol == Protocol::Serial {
        let on = |k: &str| num(k).unwrap_or(0) != 0;
        let serial = SerialSettings {
            port: get("Com Port")
                .or_else(|| get("Linux Com Port"))
                .unwrap_or_default(),
            baud_rate: num("Baud Rate").unwrap_or(9600),
            data_bits: num("Data Bits").unwrap_or(8) as u8,
            parity: match num("Parity") {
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
            // 0 = 1, 1 = 1,5, 2 = 2 (constantes de la API de Windows).
            stop_bits: if num("Stop Bits").unwrap_or(0) > 0 {
                2
            } else {
                1
            },
            flow_control: if on("CTS Flow") || on("DSR Flow") {
                "hardware"
            } else if on("XON Flow") {
                "software"
            } else {
                "none"
            }
            .into(),
        };
        out.drafts.push(Draft {
            name: name.into(),
            folder,
            settings: Settings {
                protocol: Some(protocol),
                serial: Some(serial),
                ..Default::default()
            },
            notes,
            warnings,
            ..Default::default()
        });
        return;
    }

    let (host, username) = split_user(&get("Hostname").unwrap_or_default(), get("Username"));
    let own_port = match proto_name.as_str() {
        "SSH1" => port("[SSH1] Port"),
        "SSH2" => port("[SSH2] Port"),
        _ => port("Port"),
    };
    let mut settings = Settings {
        protocol: Some(protocol),
        host: Some(host),
        port: port_setting(own_port, protocol),
        username,
        ..Default::default()
    };
    let mut jumps = Vec::new();
    match get("Firewall Name") {
        Some(fw) if !fw.eq_ignore_ascii_case("none") => match fw.strip_prefix("Session:") {
            Some(s) if protocol == Protocol::Ssh => jumps.push(JumpSpec {
                session: Some(s.trim().into()),
                ..Default::default()
            }),
            _ => {
                let spec = firewalls.get(&fw).map(proxy_spec).unwrap_or_default();
                set_proxy(&mut settings, &mut warnings, spec, fw);
            }
        },
        _ => {}
    }
    if protocol == Protocol::Ssh {
        // Con "Use Global Public Key" el archivo de la sesión no se usa.
        if num("Use Global Public Key") != Some(1)
            && let Some(key) = get("Identity Filename V2").or_else(|| get("Identity Filename"))
        {
            let key = key.split("::").next().unwrap_or_default().to_string();
            if key.contains("${") {
                warnings.push(warning("keyPath", key));
            } else {
                settings.auth = non_empty(&key).map(key_file);
            }
        }
        let forwards: usize = ["Port Forward Table V2", "Reverse Forward Table V2"]
            .iter()
            .filter_map(|k| get(k))
            .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
            .sum();
        if forwards > 0 {
            warnings.push(warning("tunnelsSkipped", forwards.to_string()));
        }
    }
    out.drafts.push(Draft {
        name: name.into(),
        folder,
        settings,
        jumps,
        notes,
        warnings,
        gateway: false,
    });
}
