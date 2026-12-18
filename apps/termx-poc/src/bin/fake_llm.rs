//! `termx-fake-llm --port 11434 [--delay-ms 800]`
//! Simulador de un motor LLM local: habla la API de Ollama y la compatible con OpenAI
//! (LM Studio, llama.cpp) en el mismo puerto. Sirve para probar la IA de TermX sin modelos.
//! Para que la detección automática lo encuentre, usa los puertos por defecto:
//! 11434 (Ollama), 1234 (LM Studio) u 8080 (llama.cpp).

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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let llm = spawn_llm(
        args.port,
        LlmOptions {
            delay: Duration::from_millis(args.delay_ms),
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
