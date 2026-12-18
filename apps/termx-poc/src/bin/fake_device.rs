//! `termx-fake-device --persona huawei --port 2222 [--sftp-root DIR] [--telnet-port 2323]`
//! Simulador SSH (y Telnet) de equipos de red para desarrollo (acepta cualquier contraseña).
//! También sirve de bastión: acepta `direct-tcpip` hacia 127.0.0.1 y reenvíos remotos.

use std::path::PathBuf;

use clap::Parser;
use termx_poc::fake_device::{self, Persona, SimOptions};

#[derive(Parser)]
#[command(about = "Simulador SSH de equipos de red para probar TermX")]
struct Args {
    /// cisco | huawei | comware | aruba | juniper | nokia | mikrotik | fortigate | linux
    #[arg(long, default_value = "huawei")]
    persona: String,
    #[arg(long, default_value_t = 2222)]
    port: u16,
    /// Carpeta que el subsistema SFTP sirve como `/`.
    #[arg(long)]
    sftp_root: Option<PathBuf>,
    /// Abre además un servidor Telnet con la misma persona en este puerto.
    #[arg(long)]
    telnet_port: Option<u16>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let persona =
        Persona::parse(&args.persona).ok_or_else(|| anyhow::anyhow!("persona desconocida"))?;
    let mut opts = SimOptions::new(persona)?;
    opts.sftp_root = args.sftp_root;
    let port = fake_device::spawn_with(opts, args.port).await?;
    eprintln!("Simulador {persona:?} escuchando en 127.0.0.1:{port} (Ctrl+C para salir)");
    if let Some(p) = args.telnet_port {
        let telnet = fake_device::spawn_telnet(persona, p).await?;
        eprintln!("Telnet {persona:?} en 127.0.0.1:{}", telnet.port);
    }
    tokio::signal::ctrl_c().await?;
    Ok(())
}
