//! `termx-fake-device --persona huawei --port 2222`
//! Simulador SSH de equipos de red para desarrollo (acepta cualquier contraseña).

use clap::Parser;
use termx_poc::fake_device::{self, Persona};

#[derive(Parser)]
#[command(about = "Simulador SSH de equipos de red para probar TermX")]
struct Args {
    /// cisco | huawei | comware | juniper | mikrotik | linux
    #[arg(long, default_value = "huawei")]
    persona: String,
    #[arg(long, default_value_t = 2222)]
    port: u16,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let persona =
        Persona::parse(&args.persona).ok_or_else(|| anyhow::anyhow!("persona desconocida"))?;
    let port = fake_device::spawn(persona, args.port).await?;
    eprintln!("Simulador {persona:?} escuchando en 127.0.0.1:{port} (Ctrl+C para salir)");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
