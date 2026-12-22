//! Texto de archivos ajenos: codificación, `%XX` y rutas.

use std::path::PathBuf;

/// UTF-16 con BOM (`.reg`), UTF-8 o, si no lo es, Windows-1252 (MobaXterm).
pub fn decode(bytes: &[u8]) -> String {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc
            .decode_without_bom_handling(&bytes[bom..])
            .0
            .into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.into(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

/// Nombre de sesión de PuTTY (`lab%20core`).
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16));
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (hex(i + 1), hex(i + 2))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    decode(&out)
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// `[::1]:22` / `host:22` / `host` → host sin corchetes y puerto.
pub fn host_port(s: &str) -> Option<(String, Option<u16>)> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => Some(p.parse().ok()?),
            None => None,
        };
        return Some((host.into(), port));
    }
    // Una IPv6 sin corchetes no lleva puerto.
    if s.matches(':').count() == 1 {
        let (host, port) = s.split_once(':')?;
        return Some((host.into(), Some(port.parse().ok()?)));
    }
    Some((s.into(), None))
}

/// `[bind:]puerto` (lado que escucha de un túnel).
pub fn bind_port(s: &str) -> Option<(String, u16)> {
    let (bind, port) = match s.trim().rsplit_once([':', '/']) {
        Some((b, p)) => (b.trim_start_matches('[').trim_end_matches(']'), p),
        None => ("", s.trim()),
    };
    let bind = match bind {
        "*" => "0.0.0.0",
        "localhost" => "127.0.0.1",
        b => b,
    };
    Some((bind.into(), port.parse().ok()?))
}

/// `host:puerto` obligatorio (destino de un túnel); OpenSSH también admite `host/puerto`.
pub fn dest(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    if let Some((h, p)) = s.rsplit_once('/') {
        return (!h.is_empty()).then_some((h.into(), p.parse().ok()?));
    }
    let (host, port) = host_port(s)?;
    (!host.is_empty()).then_some((host, port?))
}

/// Palabras separadas por espacios, con comillas dobles; ` #` empieza un comentario.
pub fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '#' if !quoted && !any => break,
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}
