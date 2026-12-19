//! `termx-fake-llm --port 11434 [--delay-ms 800]`
//! Simulador de un motor LLM local: habla la API de Ollama y la compatible con OpenAI
//! (LM Studio, llama.cpp) en el mismo puerto. Sirve para probar la IA de TermX sin modelos.
//! Para que la detección automática lo encuentre, usa los puertos por defecto:
//! 11434 (Ollama), 1234 (LM Studio) u 8080 (llama.cpp).
//!
//! También acepta los argumentos con los que TermX arranca su motor integrado
//! (`--host --model --alias --ctx-size …`), así que sirve como `TERMX_LLAMA_SERVER` en
//! pruebas: si `--model` no es un GGUF, sale con error como el `llama-server` real.

use std::time::Duration;

use clap::Parser;
use termx_poc::fake_device::llm::{LlmOptions, spawn_llm};

#[derive(Parser)]
#[command(about = "Simulador de motor LLM local para probar la IA de TermX")]
struct Args {
    #[arg(long, default_value_t = 11434)]
    port: u16,
    /// Retraso antes de cada respuesta de chat, en milisegundos.
    #[arg(long, default_value_t = 0)]
    delay_ms: u64,
    /// Retraso antes de empezar a escuchar (simula la carga del modelo), en milisegundos.
    #[arg(long, default_value_t = 0)]
    load_ms: u64,

    // ── Compatibilidad con `llama-server` ──────────────────────────────────────────────
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long)]
    model: Option<std::path::PathBuf>,
    #[arg(long)]
    alias: Option<String>,
    #[arg(long)]
    ctx_size: Option<u32>,
    #[arg(long)]
    n_gpu_layers: Option<u32>,
    #[arg(long)]
    threads: Option<usize>,
    #[arg(long)]
    reasoning_budget: Option<i32>,
    #[arg(long)]
    jinja: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.host != "127.0.0.1" {
        anyhow::bail!("el simulador solo escucha en 127.0.0.1");
    }
    // Como llama.cpp: un archivo que no empieza por la firma GGUF no se carga.
    if let Some(model) = &args.model
        && !std::fs::read(model).is_ok_and(|b| b.starts_with(b"GGUF"))
    {
        anyhow::bail!("failed to load model '{}'", model.display());
    }
    tokio::time::sleep(Duration::from_millis(args.load_ms)).await;
    let llm = spawn_llm(
        args.port,
        LlmOptions {
            delay: Duration::from_millis(args.delay_ms),
            openai_model: args.alias.clone(),
        },
    )
    .await?;
    eprintln!(
        "LLM simulado en {} (Ollama + OpenAI compatible; GET /__stats). Ctrl+C para salir",
        llm.url
    );
    tokio::signal::ctrl_c().await?;
    Ok(())
}
