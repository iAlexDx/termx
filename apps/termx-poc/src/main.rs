//! # TermX PoC
//!
//! ```text
//! termx-poc connect admin@10.0.0.1 [-p 22] [-k ~/.ssh/id_ed25519] [--ai] [--ask "..."]
//! termx-poc replay samples/huawei_vrp.txt [--banner SSH-2.0-HUAWEI-1.5] [--ai] [--ask "..."]
//! ```
//!
//! Flujo de `connect`:
//! 1. Conecta por SSH (russh), captura el banner → Capa 1.
//! 2. Abre PTY + shell. Cada fragmento de salida va a la pantalla **y** (sin bloquear)
//!    al actor de fingerprinting → Capas 2 y 3. El título de la ventana muestra el resultado.
//! 3. Si la IA está activa, `Ctrl+G` construye el contexto bajo demanda, pide una sugerencia
//!    al LLM local y la **inserta** en la línea de comandos sin pulsar Enter.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use bytes::Bytes;
use clap::{Parser, Subcommand};
use termx_fingerprint::{FingerprintEngine, ManualHint, NetOs, Vendor};
use termx_poc::pipeline::{FingerprintHandle, SessionSnapshot, status_line};
use termx_ssh::{PtyEvent, SshAuth, SshConfig, SshConnection};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(
    name = "termx-poc",
    version,
    about = "PoC de TermX: SSH + fingerprinting + IA local opcional"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args, Clone)]
struct AiArgs {
    /// Activa el módulo de IA local (por defecto: apagado, coste cero).
    #[arg(long)]
    ai: bool,
    /// ollama | lmstudio | llamacpp
    #[arg(long, default_value = "ollama")]
    ai_provider: String,
    /// Endpoint local del proveedor (solo loopback).
    #[arg(long)]
    ai_url: Option<String>,
    #[arg(long)]
    ai_model: Option<String>,
    /// Petición en lenguaje natural para el copiloto (si no se da: "explica el último error").
    #[arg(long)]
    ask: Option<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Sesión SSH interactiva real.
    Connect {
        /// usuario@host
        target: String,
        #[arg(short, long, default_value_t = 22)]
        port: u16,
        /// Llave privada (Ed25519/RSA/ECDSA). Sin ella se pide contraseña (o TERMX_PASSWORD).
        #[arg(short = 'k', long)]
        key: Option<PathBuf>,
        /// Habilita algoritmos legacy (DH-group14-sha1, AES-CBC) para equipos antiguos.
        #[arg(long)]
        legacy: bool,
        /// Capa 4: etiqueta manual de fabricante (cisco, huawei, juniper, …).
        #[arg(long)]
        vendor: Option<String>,
        #[command(flatten)]
        ai: AiArgs,
    },
    /// Reproduce una captura de consola a través del motor (sin red). Ideal para tests.
    Replay {
        file: PathBuf,
        #[arg(long)]
        banner: Option<String>,
        #[command(flatten)]
        ai: AiArgs,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_env("TERMX_LOG"))
        .with_writer(std::io::stderr)
        .init();

    match Cli::parse().cmd {
        Cmd::Connect {
            target,
            port,
            key,
            legacy,
            vendor,
            ai,
        } => connect(target, port, key, legacy, vendor, ai).await,
        Cmd::Replay { file, banner, ai } => replay(file, banner, ai).await,
    }
}

// ─────────────────────────────── replay ────────────────────────────────

async fn replay(file: PathBuf, banner: Option<String>, ai_args: AiArgs) -> Result<()> {
    let data =
        std::fs::read(&file).with_context(|| format!("no se pudo leer {}", file.display()))?;
    // En replay usamos el motor directamente (síncrono) para ver cada cambio de estado.
    let mut engine = FingerprintEngine::default();
    if let Some(b) = banner {
        if let Some(fp) = engine.on_banner(&b) {
            println!("» [banner] {}", status_line(&fp));
        }
    }
    // Byte a byte: emula el eco carácter a carácter de una sesión interactiva y fuerza
    // el peor caso de fragmentación (prompts y secuencias ANSI partidas).
    for byte in data.chunks(1) {
        if let Some(fp) = engine.feed(byte) {
            println!("» {}", status_line(&fp));
        }
    }
    let snapshot = SessionSnapshot {
        fingerprint: engine.current().clone(),
        recent_lines: engine.recent_lines(20),
    };
    println!(
        "\nResultado final:\n{}",
        serde_json::to_string_pretty(&snapshot.fingerprint)?
    );
    run_copilot_once(&snapshot, &ai_args).await;
    Ok(())
}

// ─────────────────────────────── connect ───────────────────────────────

async fn connect(
    target: String,
    port: u16,
    key: Option<PathBuf>,
    legacy: bool,
    vendor: Option<String>,
    ai_args: AiArgs,
) -> Result<()> {
    let (user, host) = target
        .split_once('@')
        .context("formato esperado: usuario@host")?;
    let auth = match key {
        Some(path) => SshAuth::PrivateKey {
            path,
            passphrase: std::env::var("TERMX_KEY_PASSPHRASE").ok(),
            certificate: None,
        },
        None => SshAuth::Password(match std::env::var("TERMX_PASSWORD") {
            Ok(p) => p,
            Err(_) => rpassword::prompt_password(format!("Contraseña de {target}: "))?,
        }),
    };
    let mut cfg = SshConfig::new(host, port, user, auth);
    cfg.legacy_algorithms = legacy;

    let conn = SshConnection::connect(&cfg)
        .await
        .context("fallo al conectar")?;
    eprintln!(
        "Conectado. Banner: {}  ·  Host key: {}",
        conn.server_banner(),
        conn.host_fingerprint().unwrap_or("?")
    );

    let fp = FingerprintHandle::spawn(vendor.as_deref().and_then(parse_vendor_hint));
    fp.set_banner(conn.server_banner()).await;

    #[cfg(feature = "ai")]
    let ai = enable_ai(&ai_args).await;
    #[cfg(feature = "ai")]
    if ai.is_some() {
        eprintln!(
            "IA local activa. Pulsa Ctrl+G para pedir una sugerencia (se inserta, no se ejecuta)."
        );
    }

    #[cfg(not(feature = "ai"))]
    let _ = &ai_args;

    let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 32));
    let mut pty = conn.open_pty(&cfg.term, cols.into(), rows.into()).await?;
    let writer = pty.writer.clone();

    // Canal para avisos de UI (sugerencias de IA) → los escribe solo la tarea de salida.
    #[cfg_attr(not(feature = "ai"), allow(unused_variables))]
    let (notice_tx, mut notice_rx) = mpsc::channel::<String>(8);

    crossterm::terminal::enable_raw_mode()?;
    let _raw_guard = RawModeGuard;

    // Entrada: teclado → PTY. Ctrl+G (0x07) invoca al copiloto si la IA está activa.
    let input_writer = writer.clone();
    #[cfg(feature = "ai")]
    let (input_fp, input_ai, ask) = (fp.clone(), ai.clone(), ai_args.ask.clone());
    let input = tokio::spawn(async move {
        let mut stdin = tokio::io::stdin();
        let mut buf = [0u8; 1024];
        loop {
            let n = match stdin.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            #[cfg(feature = "ai")]
            if let (Some(ai), [0x07]) = (&input_ai, &buf[..n]) {
                let (ai, fp, w, tx, ask) = (
                    ai.clone(),
                    input_fp.clone(),
                    input_writer.clone(),
                    notice_tx.clone(),
                    ask.clone(),
                );
                tokio::spawn(async move { copilot_insert(ai, fp, w, tx, ask).await });
                continue;
            }
            if input_writer
                .write(Bytes::copy_from_slice(&buf[..n]))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    // Redimensionado: sondeo barato (en la app, lo envía el addon `fit` de xterm.js).
    let resize_writer = writer.clone();
    let resize = tokio::spawn(async move {
        let mut last = (cols, rows);
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tick.tick().await;
            if let Ok(size) = crossterm::terminal::size() {
                if size != last
                    && resize_writer
                        .resize(size.0.into(), size.1.into())
                        .await
                        .is_ok()
                {
                    last = size;
                }
            }
        }
    });

    // Salida: PTY → pantalla (+ copia no bloqueante al actor) + título con el fingerprint.
    let mut stdout = tokio::io::stdout();
    let mut fp_updates = fp.subscribe();
    let exit_status = loop {
        tokio::select! {
            ev = pty.events.recv() => match ev {
                Some(PtyEvent::Data(chunk)) => {
                    stdout.write_all(&chunk).await?;
                    stdout.flush().await?;
                    fp.observe(&chunk);
                }
                Some(PtyEvent::Closed { exit_status, .. }) => break exit_status,
                None => break None,
            },
            Ok(()) = fp_updates.changed() => {
                let title = status_line(&fp_updates.borrow_and_update());
                stdout.write_all(format!("\x1b]0;{title}\x07").as_bytes()).await?;
                stdout.flush().await?;
            }
            Some(notice) = notice_rx.recv() => {
                stdout.write_all(notice.as_bytes()).await?;
                stdout.flush().await?;
            }
        }
    };

    input.abort();
    resize.abort();
    drop(_raw_guard);
    let final_fp = fp.current();
    eprintln!(
        "\r\nSesión cerrada (exit {exit_status:?}). Último fingerprint: {}",
        status_line(&final_fp)
    );
    let _ = conn.disconnect().await;
    #[cfg(feature = "ai")]
    if let Some(ai) = ai {
        ai.disable().await;
    }
    Ok(())
}

struct RawModeGuard;
impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

fn parse_vendor_hint(s: &str) -> Option<ManualHint> {
    let vendor = match s.to_ascii_lowercase().as_str() {
        "cisco" => Vendor::Cisco,
        "huawei" => Vendor::Huawei,
        "comware" | "h3c" | "hp" => Vendor::HpComware,
        "aruba" => Vendor::HpAruba,
        "juniper" | "junos" => Vendor::Juniper,
        "nokia" => Vendor::Nokia,
        "mikrotik" => Vendor::MikroTik,
        "fortinet" | "fortigate" => Vendor::Fortinet,
        "linux" => Vendor::Linux,
        _ => return None,
    };
    Some(ManualHint {
        vendor,
        os: NetOs::Unknown,
        force: false,
    })
}

// ───────────────────────────── IA (opcional) ─────────────────────────────

#[cfg(feature = "ai")]
async fn enable_ai(args: &AiArgs) -> Option<termx_ai::AiController> {
    use termx_ai::{AiConfig, AiController, ProviderKind, providers};
    if !args.ai {
        return None; // interruptor apagado: no se crea nada
    }
    let (provider, default_url) = match args.ai_provider.as_str() {
        "lmstudio" => (ProviderKind::LmStudio, providers::LM_STUDIO_DEFAULT_URL),
        "llamacpp" => (ProviderKind::LlamaCpp, providers::LLAMA_CPP_DEFAULT_URL),
        _ => (ProviderKind::Ollama, providers::OLLAMA_DEFAULT_URL),
    };
    let ai = AiController::default();
    let cfg = AiConfig {
        provider,
        base_url: args
            .ai_url
            .clone()
            .unwrap_or_else(|| default_url.to_string()),
        model: args.ai_model.clone(),
        context_lines: 40,
        engine: None,
    };
    match ai.enable(cfg).await {
        Ok(info) => {
            eprintln!(
                "IA: {:?} en {} · modelos: {:?} · usando {:?}",
                info.kind,
                info.base_url,
                info.models,
                ai.active_model()
            );
            Some(ai)
        }
        Err(e) => {
            eprintln!("IA no disponible ({e}). TermX sigue funcionando sin IA.");
            None
        }
    }
}

#[cfg(feature = "ai")]
fn task_for(ask: Option<String>) -> termx_ai::CopilotTask {
    match ask {
        Some(request) => termx_ai::CopilotTask::Translate { request },
        None => termx_ai::CopilotTask::ExplainError,
    }
}

/// Ctrl+G en sesión interactiva: contexto bajo demanda → LLM local → insertar (sin Enter).
#[cfg(feature = "ai")]
async fn copilot_insert(
    ai: termx_ai::AiController,
    fp: FingerprintHandle,
    writer: termx_ssh::PtyWriter,
    notice: mpsc::Sender<String>,
    ask: Option<String>,
) {
    let Some(snapshot) = fp.snapshot(ai.context_lines()).await else {
        return;
    };
    let ctx = termx_poc::pipeline::to_ai_context(&snapshot);
    let msg = match ai.suggest(ctx, task_for(ask)).await {
        Ok(s) => {
            if let Some(first) = s.commands.first() {
                // Insertar en terminal: se escribe el texto, NUNCA el retorno de carro.
                let _ = writer.write(Bytes::from(first.clone())).await;
            }
            format!(
                "\r\n\x1b[33m[TermX IA · riesgo {:?}] {}\r\n  {}\x1b[0m\r\n",
                s.risk,
                s.explanation,
                s.commands.join("\r\n  ")
            )
        }
        Err(e) => format!("\r\n\x1b[31m[TermX IA] {e}\x1b[0m\r\n"),
    };
    let _ = notice.send(msg).await;
}

async fn run_copilot_once(snapshot: &SessionSnapshot, args: &AiArgs) {
    #[cfg(feature = "ai")]
    {
        let Some(ai) = enable_ai(args).await else {
            if !args.ai {
                println!("\n(IA apagada: no se construyó contexto ni se cargó ningún adaptador)");
            }
            return;
        };
        let ctx = termx_poc::pipeline::to_ai_context(snapshot);
        println!(
            "\nContexto preparado para la IA:\n{}",
            serde_json::to_string_pretty(&ctx).unwrap_or_default()
        );
        match ai.suggest(ctx, task_for(args.ask.clone())).await {
            Ok(s) => println!(
                "\nSugerencia (no se ejecuta):\n{}",
                serde_json::to_string_pretty(&s).unwrap_or_default()
            ),
            Err(e) => println!("\nIA: {e}"),
        }
        ai.disable().await;
    }
    #[cfg(not(feature = "ai"))]
    {
        let _ = (snapshot, args);
        println!("\n(binario compilado sin el módulo de IA)");
    }
}
