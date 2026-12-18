//! El módulo de IA contra el LLM simulado de `termx-testkit`: proveedores, detección y,
//! sobre todo, el criterio de la Fase 4: **apagada no cuesta nada**.

use std::sync::atomic::Ordering;
use std::time::Duration;

use termx_ai::{
    AiConfig, AiController, CopilotTask, DeviceContext, Language, ProviderKind, Risk,
    detect_providers_at,
};
use termx_testkit::llm::{FakeLlm, LlmOptions, spawn_llm};

/// El simulador vive en otro hilo con su propio runtime: así sus tareas no cuentan
/// en las métricas del runtime de la prueba.
fn llm_in_thread() -> FakeLlm {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            tx.send(spawn_llm(0, LlmOptions::default()).await.unwrap())
                .unwrap();
            std::future::pending::<()>().await;
        });
    });
    rx.recv().unwrap()
}

fn huawei_ctx(language: Language) -> DeviceContext {
    DeviceContext {
        vendor: "Huawei".into(),
        os: "HuaweiVrp".into(),
        mode: "User".into(),
        hostname: Some("PE-HW-01".into()),
        recent_output: vec![
            "<PE-HW-01>show ip interface brief".into(),
            "                  ^".into(),
            "Error: Unrecognized command found at '^' position.".into(),
            "<PE-HW-01>".into(),
        ],
        language,
    }
}

async fn settle_tasks(baseline: usize) -> usize {
    let metrics = tokio::runtime::Handle::current().metrics();
    for _ in 0..50 {
        if metrics.num_alive_tasks() <= baseline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    metrics.num_alive_tasks()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_means_no_tasks_and_no_requests() {
    let llm = llm_in_thread();
    let metrics = tokio::runtime::Handle::current().metrics();
    let baseline = metrics.num_alive_tasks();

    // Apagada: crear y consultar el interruptor no lanza nada ni habla con nadie.
    let ai = AiController::default();
    assert!(!ai.is_enabled());
    assert!(ai.active_model().is_none());
    assert!(
        ai.suggest(huawei_ctx(Language::Es), CopilotTask::ExplainError)
            .await
            .is_err()
    );
    assert_eq!(metrics.num_alive_tasks(), baseline);
    assert_eq!(llm.stats.requests.load(Ordering::Relaxed), 0);

    // Encendida y usada…
    let cfg = AiConfig {
        base_url: llm.url.clone(),
        ..AiConfig::default()
    };
    ai.enable(cfg).await.unwrap();
    let s = ai
        .suggest(huawei_ctx(Language::Es), CopilotTask::ExplainError)
        .await
        .unwrap();
    assert_eq!(s.commands, ["display interface brief"]);

    // …y apagada otra vez: se pide al proveedor soltar el modelo y no queda ninguna tarea.
    ai.disable().await;
    assert!(!ai.is_enabled());
    assert_eq!(llm.stats.releases.load(Ordering::Relaxed), 1);
    assert_eq!(settle_tasks(baseline).await, baseline);
    let before = llm.stats.requests.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(llm.stats.requests.load(Ordering::Relaxed), before);
}

#[tokio::test]
async fn lm_studio_and_llama_cpp_use_the_openai_api() {
    let llm = llm_in_thread();
    for kind in [ProviderKind::LmStudio, ProviderKind::LlamaCpp] {
        let ai = AiController::default();
        let info = ai
            .enable(AiConfig {
                provider: kind,
                base_url: llm.url.clone(),
                ..AiConfig::default()
            })
            .await
            .unwrap();
        assert_eq!(info.kind, kind);
        assert_eq!(info.models, ["qwen2.5-coder-7b-instruct"]);
        let s = ai
            .suggest(
                huawei_ctx(Language::En),
                CopilotTask::Translate {
                    request: "shut down GigabitEthernet0/0/2".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            s.commands,
            ["system-view", "interface GigabitEthernet0/0/2", "shutdown"]
        );
        assert_eq!(s.risks, [Risk::Config, Risk::Low, Risk::Destructive]);
        assert_eq!(s.risk, Risk::Destructive);
        assert!(s.explanation.starts_with("Enters"));
        ai.disable().await;
    }
}

#[tokio::test]
async fn detection_finds_running_providers_and_skips_remote_ones() {
    let llm = llm_in_thread();
    let found = detect_providers_at(&[
        (ProviderKind::Ollama, &llm.url),
        (ProviderKind::LmStudio, "http://127.0.0.1:9"), // nada escuchando
        (ProviderKind::LlamaCpp, "http://192.168.1.50:8080"), // no es local: ni se intenta
    ])
    .await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, ProviderKind::Ollama);
    assert_eq!(found[0].models.len(), 2);
}
