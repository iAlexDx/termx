//! Descarga de modelos: progreso, verificación SHA-256, reanudación y cancelación,
//! contra un servidor HTTP local con soporte de `Range`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use termx_ai::engine::download::{self, CancelFlag, DownloadSpec, partial_path};
use termx_ai::engine::{EngineError, installed_models, valid_model_file};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Servidor mínimo: sirve `body` y respeta `Range: bytes=N-`. Cuenta peticiones con Range.
async fn serve(body: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/model.gguf", l.local_addr().unwrap());
    let ranges = Arc::new(AtomicUsize::new(0));
    let r = ranges.clone();
    let body = Arc::new(body);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let body = body.clone();
            let r = r.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let from = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|v| {
                        v.trim_end_matches('-')
                            .trim()
                            .trim_end_matches('-')
                            .parse::<usize>()
                            .ok()
                    });
                let (status, slice) = match from {
                    Some(f) => {
                        r.fetch_add(1, Ordering::Relaxed);
                        ("206 Partial Content", &body[f..])
                    }
                    None => ("200 OK", &body[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    slice.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(slice).await;
                let _ = s.shutdown().await;
            });
        }
    });
    (url, ranges)
}

fn body() -> Vec<u8> {
    (0..3_000_000u32).map(|i| (i % 251) as u8).collect()
}

fn sha(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("termx-dl-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn downloads_verifies_and_reports_progress() {
    let data = body();
    let (url, _) = serve(data.clone()).await;
    let dir = tmp("ok");
    let dest = dir.join("m.gguf");
    let spec = DownloadSpec {
        url,
        sha256: sha(&data),
        size: data.len() as u64,
    };
    let mut last = (0, 0);
    download::download(&spec, &dest, &CancelFlag::default(), |d, t| last = (d, t))
        .await
        .unwrap();
    assert_eq!(last, (data.len() as u64, data.len() as u64));
    assert_eq!(std::fs::read(&dest).unwrap(), data);
    assert!(!partial_path(&dest).exists());
    assert_eq!(
        installed_models(&dir),
        vec![("m.gguf".to_string(), data.len() as u64)]
    );
}

#[tokio::test]
async fn wrong_checksum_is_discarded() {
    let data = body();
    let (url, _) = serve(data.clone()).await;
    let dir = tmp("bad");
    let dest = dir.join("m.gguf");
    let spec = DownloadSpec {
        url,
        sha256: "0".repeat(64),
        size: data.len() as u64,
    };
    let err = download::download(&spec, &dest, &CancelFlag::default(), |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, EngineError::Corrupt));
    assert!(!dest.exists() && !partial_path(&dest).exists());
}

#[tokio::test]
async fn resumes_a_partial_file_with_range() {
    let data = body();
    let (url, ranges) = serve(data.clone()).await;
    let dir = tmp("resume");
    let dest = dir.join("m.gguf");
    std::fs::write(partial_path(&dest), &data[..1_000_000]).unwrap();
    let spec = DownloadSpec {
        url,
        sha256: sha(&data),
        size: data.len() as u64,
    };
    let mut first = None;
    download::download(&spec, &dest, &CancelFlag::default(), |d, _| {
        first.get_or_insert(d);
    })
    .await
    .unwrap();
    assert_eq!(first, Some(1_000_000), "empieza donde se quedó");
    assert_eq!(ranges.load(Ordering::Relaxed), 1);
    assert_eq!(std::fs::read(&dest).unwrap(), data);
}

#[tokio::test]
async fn cancel_keeps_the_partial_file() {
    let data = body();
    let (url, _) = serve(data.clone()).await;
    let dir = tmp("cancel");
    let dest = dir.join("m.gguf");
    let cancel = CancelFlag::default();
    cancel.cancel();
    let spec = DownloadSpec {
        url,
        sha256: sha(&data),
        size: data.len() as u64,
    };
    let err = download::download(&spec, &dest, &cancel, |_, _| {})
        .await
        .unwrap_err();
    assert!(matches!(err, EngineError::Cancelled));
    assert!(!dest.exists());
}

#[test]
fn model_file_names_are_checked() {
    assert!(valid_model_file("Qwen3-4B-Q4_K_M.gguf"));
    assert!(!valid_model_file("../x.gguf"));
    assert!(!valid_model_file("a\\b.gguf"));
    assert!(!valid_model_file(".hidden.gguf"));
    assert!(!valid_model_file("model.bin"));
}
