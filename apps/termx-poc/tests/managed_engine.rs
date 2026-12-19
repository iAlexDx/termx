//! Motor integrado: TermX arranca `llama-server`, enciende el copiloto contra él y lo mata
//! al apagar. Aquí con `termx-fake-llm` en el papel de `llama-server`.
//!
//! Con `TERMX_REAL_LLAMA_SERVER` y `TERMX_REAL_MODEL` (CI, flujo de instaladores) la misma
//! prueba corre contra el `llama-server` real de llama.cpp y un modelo GGUF diminuto.

use std::path::PathBuf;
use std::time::Duration;

use termx_ai::engine::{EngineConfig, EngineError, ManagedEngine};
use termx_ai::{AiConfig, AiController, AiError, CopilotTask, DeviceContext, ProviderKind};

fn fake_server() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_termx-fake-llm"))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termx-engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn builtin(engine: EngineConfig) -> AiConfig {
    AiConfig {
        provider: ProviderKind::Builtin,
        base_url: String::new(),
        model: None,
        context_lines: 40,
        engine: Some(engine),
    }
}

async fn port_closed(url: &str) -> bool {
    let addr = url.trim_start_matches("http://");
    for _ in 0..40 {
        if tokio::net::TcpStream::connect(addr).await.is_err() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn starts_the_engine_answers_and_stops_it() {
    let dir = tmp("ok");
    let model = dir.join("Tiny-Q4.gguf");
    std::fs::write(&model, b"GGUF").unwrap();
    let ai = AiController::default();
    let info = ai
        .enable(builtin(EngineConfig::new(
            fake_server(),
            model,
            dir.join("engine.log"),
        )))
        .await
        .unwrap();
    assert_eq!(info.kind, ProviderKind::Builtin);
    assert!(info.base_url.starts_with("http://127.0.0.1:"));
    assert_eq!(ai.active_model().as_deref(), Some("Tiny-Q4"));
    assert!(ai.engine_pid().is_some());

    let out = ai
        .suggest(DeviceContext::default(), CopilotTask::ExplainError)
        .await
        .unwrap();
    assert!(!out.explanation.is_empty());

    ai.disable().await;
    assert!(!ai.is_enabled());
    assert!(ai.engine_pid().is_none());
    assert!(
        port_closed(&info.base_url).await,
        "el proceso del motor sigue escuchando"
    );
}

#[tokio::test]
async fn missing_model_or_engine_is_reported() {
    let dir = tmp("missing");
    let ai = AiController::default();
    let err = ai
        .enable(builtin(EngineConfig::new(
            fake_server(),
            dir.join("no-existe.gguf"),
            dir.join("engine.log"),
        )))
        .await
        .unwrap_err();
    assert!(matches!(err, AiError::Engine(EngineError::NoModel)));

    let model = dir.join("m.gguf");
    std::fs::write(&model, b"GGUF").unwrap();
    let err = ai
        .enable(builtin(EngineConfig::new(
            dir.join("no-hay-motor"),
            model,
            dir.join("engine.log"),
        )))
        .await
        .unwrap_err();
    assert!(matches!(err, AiError::Engine(EngineError::NoServer)));
    assert!(!ai.is_enabled());
}

#[tokio::test]
async fn an_engine_that_dies_explains_why() {
    let dir = tmp("dies");
    let model = dir.join("roto.gguf");
    std::fs::write(&model, b"no es un modelo").unwrap();
    let err = ManagedEngine::start(&EngineConfig::new(
        fake_server(),
        model,
        dir.join("engine.log"),
    ))
    .await
    .unwrap_err();
    match err {
        EngineError::Exited { code, log } => {
            assert_ne!(code, Some(0));
            assert!(log.contains("failed to load model"), "{log}");
        }
        other => panic!("esperaba Exited, llegó {other:?}"),
    }
}

#[tokio::test]
async fn an_orphaned_engine_is_reaped_on_the_next_start() {
    let dir = tmp("orphan");
    let model = dir.join("m.gguf");
    std::fs::write(&model, b"GGUF").unwrap();
    let log = dir.join("engine.log");
    let engine = ManagedEngine::start(&EngineConfig::new(fake_server(), model, log.clone()))
        .await
        .unwrap();
    let url = engine.base_url().to_string();
    // TermX «muere»: el motor no se para y queda el archivo con su PID.
    std::mem::forget(engine);
    assert!(termx_ai::engine::server::pid_file(&log).exists());
    termx_ai::engine::reap_stale(&log);
    assert!(port_closed(&url).await, "el motor huérfano sigue vivo");
    assert!(!termx_ai::engine::server::pid_file(&log).exists());
}

/// Motor y modelo reales (solo si CI los proporciona).
#[tokio::test]
async fn real_llama_server_when_available() {
    let (Some(server), Some(model)) = (
        std::env::var_os("TERMX_REAL_LLAMA_SERVER"),
        std::env::var_os("TERMX_REAL_MODEL"),
    ) else {
        eprintln!("sin TERMX_REAL_LLAMA_SERVER/TERMX_REAL_MODEL: se omite");
        return;
    };
    let dir = tmp("real");
    let log = dir.join("engine.log");
    let cfg = EngineConfig::new(server.into(), model.into(), log.clone());
    let ai = AiController::default();
    let info = match ai.enable(builtin(cfg)).await {
        Ok(info) => info,
        Err(e) => panic!(
            "el motor real no arrancó: {e}\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        ),
    };
    eprintln!("motor real en {} · modelo {:?}", info.base_url, info.models);
    // Un modelo de juguete no devuelve JSON útil: basta con que el servidor responda y la
    // respuesta se procese sin colgarse. Un error de formato también vale.
    // Pero un error HTTP del servidor (petición rechazada) sí es un fallo.
    match ai
        .suggest(DeviceContext::default(), CopilotTask::ExplainError)
        .await
    {
        Ok(s) => eprintln!("respuesta del motor real: {s:?}"),
        Err(AiError::BadResponse(m)) if !m.starts_with("HTTP ") => {
            eprintln!("respuesta sin formato (esperable con un modelo de juguete): {m}")
        }
        Err(e) => panic!(
            "el chat con el motor real falló: {e}\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        ),
    }
    ai.disable().await;
    assert!(port_closed(&info.base_url).await);
}
