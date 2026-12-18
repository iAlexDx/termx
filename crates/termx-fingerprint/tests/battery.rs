//! Criterio de salida de la Fase 3: ≥ 95 % de aciertos sobre la batería de capturas de
//! `samples/battery/`.
//!
//! Cada archivo es una captura de consola con una cabecera:
//!
//! ```text
//! #! vendor: hp_comware        ← id de fabricante (como en la UI)
//! #! mode: config              ← user | privileged | config | unknown
//! #! host: HPE-5130            ← opcional: hostname esperado
//! #! banner: SSH-2.0-Comware-7.1.064   ← opcional: banner SSH (capa 1)
//! #! note: ...                 ← libre
//! <captura>
//! ```
//!
//! En la captura, `\e` es ESC, `\r` es CR y `\xNN` un byte; cada salto de línea se envía
//! como `\r\n`, como lo manda un equipo, y la última línea (sin salto) es el prompt.
//! Un caso solo cuenta como acierto si fabricante, modo y hostname coinciden tanto al
//! recibir la captura de golpe como troceada en fragmentos de 1 a 13 bytes.
//!
//! Para ver el informe: `cargo test -p termx-fingerprint --test battery -- --nocapture`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use termx_fingerprint::{ExecMode, Fingerprint, FingerprintEngine, Vendor};

const TARGET: f64 = 0.95;

struct Case {
    name: String,
    vendor: Vendor,
    mode: ExecMode,
    host: Option<String>,
    banner: Option<String>,
    capture: Vec<u8>,
}

fn battery_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/battery")
}

fn unescape(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.extend_from_slice(b"\r\n");
                i += 1;
            }
            b'\\' if bytes.get(i + 1) == Some(&b'e') => {
                out.push(0x1b);
                i += 2;
            }
            b'\\' if bytes.get(i + 1) == Some(&b'r') => {
                out.push(b'\r');
                i += 2;
            }
            b'\\' if bytes.get(i + 1) == Some(&b'x') && i + 3 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 2..i + 4]).expect("hex ASCII");
                out.push(u8::from_str_radix(hex, 16).expect("\\xNN válido"));
                i += 4;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn parse(path: &Path) -> Case {
    let text = std::fs::read_to_string(path).expect("captura legible");
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let mut meta = BTreeMap::new();
    let mut body = Vec::new();
    let mut in_header = true;
    for line in text.split('\n') {
        if in_header && let Some(kv) = line.strip_prefix("#! ") {
            let (k, v) = kv.split_once(':').expect("cabecera clave: valor");
            meta.insert(k.trim().to_string(), v.trim().to_string());
            continue;
        }
        in_header = false;
        body.push(line);
    }
    let name = path
        .strip_prefix(battery_dir())
        .unwrap_or(path)
        .display()
        .to_string();
    let vendor: Vendor = serde_json::from_value(serde_json::Value::String(meta["vendor"].clone()))
        .unwrap_or_else(|_| panic!("{name}: fabricante desconocido"));
    let mode: ExecMode = serde_json::from_value(serde_json::Value::String(meta["mode"].clone()))
        .unwrap_or_else(|_| panic!("{name}: modo desconocido"));
    Case {
        name,
        vendor,
        mode,
        host: meta.get("host").cloned(),
        banner: meta.get("banner").cloned(),
        capture: unescape(&body.join("\n")),
    }
}

fn run(case: &Case, chunked: bool) -> Fingerprint {
    let mut engine = FingerprintEngine::default();
    if let Some(b) = &case.banner {
        engine.on_banner(b);
    }
    if chunked {
        let mut rest = case.capture.as_slice();
        let mut size = 1;
        while !rest.is_empty() {
            let n = size.min(rest.len());
            engine.feed(&rest[..n]);
            rest = &rest[n..];
            size = size % 13 + 1;
        }
    } else {
        engine.feed(&case.capture);
    }
    engine.current().clone()
}

fn verdict(case: &Case, fp: &Fingerprint) -> Result<(), String> {
    let host_ok = case
        .host
        .as_deref()
        .is_none_or(|h| fp.hostname.as_deref() == Some(h));
    if fp.vendor == case.vendor && fp.mode == case.mode && host_ok {
        Ok(())
    } else {
        Err(format!(
            "esperado {:?}/{:?}/{:?}, obtenido {:?}/{:?}/{:?} ({:.0} %, {:?})",
            case.vendor,
            case.mode,
            case.host.as_deref().unwrap_or("-"),
            fp.vendor,
            fp.mode,
            fp.hostname.as_deref().unwrap_or("-"),
            fp.confidence * 100.0,
            fp.vendor_source
        ))
    }
}

fn load_all() -> Vec<Case> {
    let mut files = Vec::new();
    let mut dirs = vec![battery_dir()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("samples/battery existe") {
            let path = entry.expect("entrada").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "txt") {
                files.push(path);
            }
        }
    }
    files.sort();
    files.iter().map(|p| parse(p)).collect()
}

#[test]
fn battery_meets_phase3_exit_criterion() {
    let cases = load_all();
    assert!(
        cases.len() >= 80,
        "la batería debe tener al menos 80 capturas"
    );

    let mut per_vendor: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    for case in &cases {
        let result = verdict(case, &run(case, false)).and(verdict(case, &run(case, true)));
        let group = case.name.split('/').next().unwrap_or("?").to_string();
        let entry = per_vendor.entry(group).or_default();
        entry.1 += 1;
        match result {
            Ok(()) => entry.0 += 1,
            Err(e) => failures.push(format!("  ✗ {}: {e}", case.name)),
        }
    }

    let ok: usize = per_vendor.values().map(|(ok, _)| ok).sum();
    let accuracy = ok as f64 / cases.len() as f64;
    println!("\nBatería de fingerprinting ({} capturas)", cases.len());
    for (group, (ok, total)) in &per_vendor {
        println!("  {group:<12} {ok:>3}/{total:<3}");
    }
    println!(
        "  total        {ok}/{} = {:.1} %",
        cases.len(),
        accuracy * 100.0
    );
    for f in &failures {
        println!("{f}");
    }
    assert!(
        accuracy >= TARGET,
        "aciertos {:.1} % < {:.0} %:\n{}",
        accuracy * 100.0,
        TARGET * 100.0,
        failures.join("\n")
    );
}
