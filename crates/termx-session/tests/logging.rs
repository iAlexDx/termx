//! Formato del archivo de log: crudo/plano, fin de línea, notas, archivo existente,
//! división por tamaño y marca de tiempo personalizada.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::Bytes;
use termx_session::log::{LineEnding, LogConfig, OnExists};
use termx_session::{NameVars, SessionLogger};

fn temp_dir() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "termx-logging-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn vars() -> NameVars {
    NameVars {
        session: "rt01".into(),
        host: "10.0.0.1".into(),
        ..NameVars::default()
    }
}

/// Escribe los trozos, suelta el logger y espera a que el hilo vacíe el archivo.
async fn write(cfg: &LogConfig, dir: &Path, chunks: &[&[u8]]) -> PathBuf {
    let opts = cfg.options(dir, &vars()).unwrap();
    let log = SessionLogger::start(&opts).unwrap();
    let path = log.path().to_path_buf();
    log.note("--- inicio");
    for c in chunks {
        log.record(&Bytes::copy_from_slice(c));
    }
    log.note("--- fin");
    drop(log);
    settle(&path).await;
    path
}

async fn settle(path: &Path) {
    let mut last = None;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let len = std::fs::metadata(path).map(|m| m.len()).ok();
        if len.is_some() && len == last {
            return;
        }
        last = len;
    }
}

const SAMPLE: &[u8] = b"\x1b[32mRouter#\x1b[0m show clock\r\n*09:05:07 UTC\r\n\r\nRouter#";

#[tokio::test]
async fn plain_text_by_default() {
    let path = write(&LogConfig::default(), &temp_dir(), &[SAMPLE]).await;
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains('\x1b') && !text.contains('\r'), "{text:?}");
    assert!(text.contains("] Router# show clock\n"));
    assert!(text.contains("--- inicio") && text.contains("--- fin"));
}

#[tokio::test]
async fn raw_keeps_terminal_codes_and_crlf_without_notes() {
    let cfg = LogConfig {
        raw: true,
        notes: false,
        timestamps: false,
        ..LogConfig::default()
    };
    let path = write(&cfg, &temp_dir(), &[SAMPLE]).await;
    let text = std::fs::read(&path).unwrap();
    assert_eq!(text, SAMPLE, "en crudo el archivo es la salida tal cual");
}

#[tokio::test]
async fn crlf_and_custom_timestamp_with_line_numbers() {
    let cfg = LogConfig {
        notes: false,
        line_ending: LineEnding::Crlf,
        timestamp_format: "%I|".into(),
        ..LogConfig::default()
    };
    let path = write(&cfg, &temp_dir(), &[b"uno\ndos\n", b"tres\n"]).await;
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "1|uno\r\n2|dos\r\n3|tres\r\n");
}

#[tokio::test]
async fn template_with_subfolders_and_regex() {
    let dir = temp_dir();
    let cfg = LogConfig {
        file_name: "%Y/%H/%n.log".into(),
        name_regex: r"10\.0\.0\.(\d+)".into(),
        name_replace: "lab-$1".into(),
        ..LogConfig::default()
    };
    let path = write(&cfg, &dir, &[b"x\n"]).await;
    assert!(path.starts_with(&dir));
    assert!(
        path.ends_with(Path::new("lab-1").join("rt01.log")),
        "{path:?}"
    );
}

#[tokio::test]
async fn existing_file_unique_append_or_overwrite() {
    let dir = temp_dir();
    let fixed = |on_exists| LogConfig {
        file_name: "%n.log".into(),
        notes: false,
        timestamps: false,
        on_exists,
        ..LogConfig::default()
    };
    let a = write(&fixed(OnExists::Unique), &dir, &[b"a\n"]).await;
    let b = write(&fixed(OnExists::Unique), &dir, &[b"b\n"]).await;
    assert_ne!(a, b);
    assert!(b.to_string_lossy().ends_with("rt01-2.log"));

    let c = write(&fixed(OnExists::Append), &dir, &[b"c\n"]).await;
    assert_eq!(c, a);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a\nc\n");

    write(&fixed(OnExists::Overwrite), &dir, &[b"d\n"]).await;
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "d\n");
}

#[tokio::test]
async fn splits_into_new_files_past_the_size_limit() {
    let dir = temp_dir();
    let cfg = LogConfig {
        file_name: "%n.log".into(),
        max_size_mb: 1,
        timestamps: false,
        notes: false,
        ..LogConfig::default()
    };
    let line = [b'x'; 1023];
    let mut chunk = Vec::new();
    for _ in 0..100 {
        chunk.extend_from_slice(&line);
        chunk.push(b'\n');
    }
    // 15 trozos de 100 líneas: la cola del escritor no se llena.
    let chunks: Vec<&[u8]> = std::iter::repeat_n(chunk.as_slice(), 15).collect();
    let first = write(&cfg, &dir, &chunks).await;
    let second = dir.join("rt01-2.log");
    settle(&second).await;
    let a = std::fs::metadata(&first).unwrap().len();
    let b = std::fs::metadata(&second).unwrap().len();
    assert_eq!(a, 1024 * 1024);
    assert_eq!(a + b, 1500 * 1024);
}

#[test]
fn global_config_round_trips_and_tolerates_missing_fields() {
    let dir = temp_dir();
    let path = dir.join("logging.json");
    assert_eq!(LogConfig::load(&path), LogConfig::default());
    let cfg = LogConfig {
        enabled: true,
        file_name: "%f/%n_%Y%m%d.log".into(),
        ..LogConfig::default()
    };
    cfg.save(&path).unwrap();
    assert_eq!(LogConfig::load(&path), cfg);
    std::fs::write(&path, r#"{"enabled":true}"#).unwrap();
    let partial = LogConfig::load(&path);
    assert!(partial.enabled && partial.timestamps);
}
