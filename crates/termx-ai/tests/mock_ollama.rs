//! Ollama simulado (HTTP mínimo sobre TcpListener) para probar el adaptador sin modelos reales.

use termx_ai::{AiConfig, AiController, CopilotTask, DeviceContext, ProviderKind, Risk};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn mock_ollama() -> (String, tokio::sync::mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = listener.accept().await.unwrap();
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 64 * 1024];
                let mut req = Vec::new();
                // Leer cabeceras + cuerpo según Content-Length.
                loop {
                    let n = sock.read(&mut buf).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req);
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if req.len() >= h + 4 + len {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&req).to_string();
                let body = if text.starts_with("GET /api/tags") {
                    r#"{"models":[{"name":"qwen2.5-coder:7b"},{"name":"llama3.2:3b"}]}"#.to_string()
                } else if text.starts_with("POST /api/chat") {
                    let _ = tx.send(text.clone()).await;
                    let content = r#"{\"commands\":[\"system-view\",\"interface GigabitEthernet0/0/2\",\"shutdown\"],\"explanation\":\"Entra en vista de sistema y apaga la interfaz.\"}"#;
                    format!(
                        r#"{{"message":{{"role":"assistant","content":"{content}"}},"done":true}}"#
                    )
                } else {
                    r#"{"status":"ok"}"#.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (url, rx)
}

#[tokio::test]
async fn toggle_detects_models_suggests_sanitized_and_classifies_risk() {
    let (url, mut seen) = mock_ollama().await;
    let ai = AiController::default();
    let info = ai
        .enable(AiConfig {
            provider: ProviderKind::Ollama,
            base_url: url,
            model: None,
            context_lines: 20,
            engine: None,
        })
        .await
        .unwrap();
    assert_eq!(info.models, vec!["qwen2.5-coder:7b", "llama3.2:3b"]);
    assert_eq!(ai.active_model().as_deref(), Some("qwen2.5-coder:7b"));

    let ctx = DeviceContext {
        vendor: "Huawei".into(),
        os: "HuaweiVrp".into(),
        mode: "User".into(),
        hostname: Some("PE-HW-01".into()),
        recent_output: vec![
            " local-user admin password irreversible-cipher $1a$SECRET$".into(),
            "<PE-HW-01>".into(),
        ],
        ..DeviceContext::default()
    };
    let s = ai
        .suggest(
            ctx,
            CopilotTask::Translate {
                request: "apaga la Gi0/0/2".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(s.commands[0], "system-view");
    assert_eq!(s.risk, Risk::Destructive); // `shutdown` → doble confirmación en la UI

    let request = seen.recv().await.unwrap();
    assert!(
        request.contains("Huawei"),
        "el contexto del fingerprinting viaja al modelo"
    );
    assert!(
        !request.contains("SECRET"),
        "los secretos se redactan antes de salir del proceso"
    );

    ai.disable().await;
    assert!(!ai.is_enabled());
}
