//! MobaXterm: secciones `[Bookmarks]` y `[Bookmarks_N]` de `.mxtsessions` o `MobaXterm.ini`.
//!
//! Cada sesión es `nombre=#icono#tipo%campo1%campo2…#terminal#inicio#comentario#color`.
//! El formato no está documentado por Mobatek; las posiciones de SSH salen de
//! <https://gist.github.com/Ruzgfpegk/ab597838e4abbe8de30d7224afd062ea>.

use termx_profiles::{Protocol, ProxyKind, SerialSettings, Settings};

use crate::{
    Draft, JumpSpec, Parsed,
    access::{ProxySpec, set_proxy},
    key_file, non_empty, port_setting, split_user, warning,
};

pub fn parse(text: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut folder: Option<Vec<String>> = None;
    for line in text.lines().map(str::trim) {
        // Un nombre de sesión también puede empezar por `[`: `[SW-01][10.0.0.1]=#109#…`.
        if line.starts_with('[') && line.ends_with(']') {
            folder = line.starts_with("[Bookmarks").then(Vec::new);
            continue;
        }
        let Some(path) = &mut folder else { continue };
        if let Some(rep) = line.strip_prefix("SubRep=") {
            *path = rep.split('\\').filter_map(non_empty).collect();
            continue;
        }
        // El nombre puede llevar `=`; la definición siempre empieza por `#icono#`.
        let Some(at) = line
            .match_indices('=')
            .map(|(i, _)| i)
            .find(|i| line[i + 1..].trim_start().starts_with('#'))
        else {
            continue;
        };
        let (name, def) = (line[..at].trim(), line[at + 1..].trim());
        session(name, path, def, &mut out);
    }
    out
}

/// Caracteres que MobaXterm sustituye dentro de los campos.
fn unescape(s: &str) -> String {
    s.replace("__PTVIRG__", ";")
        .replace("__DBLQUO__", "\"")
        .replace("__DIEZE__", "#")
        .replace("__PERCENT__", "%")
}

fn path(s: &str) -> Option<String> {
    let s = unescape(s)
        .replace("_ProfileDir_", "~")
        .replace("_CurrentDrive_", "C");
    non_empty(&s)
}

/// `<default>` = sin usuario propio; `[nombre]` = credencial guardada en MobaXterm.
fn user(s: &str) -> Option<String> {
    non_empty(&unescape(s)).filter(|u| !u.starts_with('<') && !u.starts_with('['))
}

fn session(name: &str, folder: &[String], def: &str, out: &mut Parsed) {
    let groups: Vec<&str> = def.split('#').collect();
    let Some(params) = groups.get(2) else { return };
    let f: Vec<&str> = params.split('%').collect();
    let get = |i: usize| f.get(i).copied().unwrap_or("");
    let kind = get(0);
    let protocol = match kind {
        "0" => Protocol::Ssh,
        "1" => Protocol::Telnet,
        "8" => Protocol::Serial,
        "2" => return out.skip("Rsh"),
        "3" => return out.skip("XDMCP"),
        "4" => return out.skip("RDP"),
        "5" => return out.skip("VNC"),
        "6" => return out.skip("FTP"),
        "7" => return out.skip("SFTP"),
        "10" => return out.skip("Shell"),
        "11" => return out.skip("Browser"),
        "14" => return out.skip("WSL"),
        n => return out.skip(&format!("MobaXterm #{n}")),
    };
    let mut warnings = Vec::new();
    let notes = groups
        .get(5)
        .and_then(|c| non_empty(&unescape(c)))
        .unwrap_or_default();
    let mut jumps = Vec::new();

    let settings = if protocol == Protocol::Serial {
        // Sin documentar, deducido de exportaciones reales: el puerto va en el campo 8
        // (`COM7  (USB-SERIAL CH340 (COM7))`) o, en versiones viejas, solo en el nombre.
        let com = f
            .iter()
            .copied()
            .chain([name])
            .find_map(com_port)
            .unwrap_or_default();
        let baud = baud(get(2));
        let code = if baud.is_some() {
            "serialCheck"
        } else {
            "serialGuess"
        };
        warnings.push(warning(code, &*com));
        Settings {
            protocol: Some(protocol),
            serial: Some(SerialSettings {
                port: com,
                baud_rate: baud.unwrap_or(9600),
                ..Default::default()
            }),
            ..Default::default()
        }
    } else {
        let (host, username) = split_user(&unescape(get(1)), user(get(3)));
        let mut s = Settings {
            protocol: Some(protocol),
            host: Some(host),
            port: port_setting(get(2).parse().ok(), protocol),
            username,
            ..Default::default()
        };
        if protocol == Protocol::Ssh {
            s.auth = path(get(14)).map(key_file);
            if let Some(c) = non_empty(&unescape(get(7))) {
                warnings.push(warning("remoteCommand", c));
            }
            let list = |i: usize| -> Vec<&str> { get(i).split("__PIPE__").collect() };
            let (ports, users, keys) = (list(9), list(10), list(15));
            for (k, host) in list(8).iter().enumerate() {
                let Some(host) = non_empty(&unescape(host)) else {
                    continue;
                };
                jumps.push(JumpSpec {
                    session: None,
                    host,
                    port: ports.get(k).and_then(|p| p.parse().ok()),
                    user: users.get(k).and_then(|u| user(u)),
                    key: keys.get(k).and_then(|p| path(p)),
                });
            }
            // 1 = SOCKS4, 2 = SOCKS5, 3 = HTTP, 4 = Telnet, 5 = comando local.
            if !matches!(get(19), "" | "0" | "-1") && !get(20).is_empty() {
                let spec = ProxySpec {
                    kind: match get(19) {
                        "2" => Some(ProxyKind::Socks5),
                        "3" => Some(ProxyKind::Http),
                        _ => None,
                    },
                    host: unescape(get(20)),
                    port: get(21).parse().unwrap_or(0),
                    user: user(get(22)),
                };
                let detail = format!("{}:{}", spec.host, get(21));
                set_proxy(&mut s, &mut warnings, spec, detail);
            }
        }
        s
    };
    out.drafts.push(Draft {
        name: unescape(name),
        folder: folder.to_vec(),
        settings,
        jumps,
        notes,
        warnings,
        gateway: false,
    });
}

/// Velocidad: `1115200` = 1 000 000 + 115 200. Un número pequeño es la posición en un menú de
/// versiones viejas, que no se puede traducir con seguridad.
fn baud(s: &str) -> Option<u32> {
    match s.parse::<u32>().ok()? {
        n @ 1_000_110.. => Some(n - 1_000_000),
        n @ 110..1_000_000 => Some(n),
        _ => None,
    }
}

/// `COM3` suelto o dentro de "USB Serial Port (COM3)".
fn com_port(s: &str) -> Option<String> {
    let up = s.to_ascii_uppercase();
    let at = up.find("COM")?;
    let digits: String = up[at + 3..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then(|| format!("COM{digits}"))
}
