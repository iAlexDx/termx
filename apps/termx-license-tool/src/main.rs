//! `termx-license`: herramienta del EMISOR de licencias (no se distribuye con la app).
//!
//! ```text
//! termx-license keygen --out emisor.key            # semilla privada (guárdala fuera del repo)
//! termx-license issue --key emisor.key --licensee "ACME S.A." --tier pro --seats 10 \
//!     --expires 2027-12-31 --updates-until 2027-12-31 > acme.lic
//! termx-license verify acme.lic --pubkey <base64>   # o sin --pubkey: llave embebida
//! termx-license issue --dev ...                     # firma con la llave de DESARROLLO
//! ```

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use termx_license::issuer::{DEV_SEED, encode_seed, issue, parse_seed};
use termx_license::{
    Feature, Gate, LicenseData, Tier, Verifier, format_date, generate_keypair, now, parse_date,
    public_key_of,
};

#[derive(Parser)]
#[command(
    name = "termx-license",
    version,
    about = "Emisor de licencias de TermX"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Genera una llave de emisor nueva: escribe la semilla privada y muestra la pública.
    Keygen {
        /// Archivo para la semilla privada (no debe existir).
        #[arg(long)]
        out: PathBuf,
    },
    /// Muestra la llave pública de una semilla.
    Pubkey {
        #[arg(long)]
        key: PathBuf,
    },
    /// Emite una licencia firmada y la escribe en la salida estándar.
    Issue {
        /// Semilla privada del emisor (de `keygen`).
        #[arg(long, required_unless_present = "dev", conflicts_with = "dev")]
        key: Option<PathBuf>,
        /// Firmar con la llave de DESARROLLO (solo vale en compilaciones de desarrollo).
        #[arg(long)]
        dev: bool,
        #[arg(long)]
        licensee: String,
        #[arg(long)]
        email: Option<String>,
        #[arg(long, default_value = "pro")]
        tier: Tier,
        #[arg(long, default_value_t = 1)]
        seats: u32,
        /// AAAA-MM-DD; sin ella, perpetua.
        #[arg(long)]
        expires: Option<String>,
        /// AAAA-MM-DD: cubre versiones publicadas hasta ese día.
        #[arg(long)]
        updates_until: Option<String>,
        /// Complementos por encima del nivel (multiExec, scripting, aiCopilot…).
        #[arg(long = "feature")]
        features: Vec<String>,
        /// Identificador; por defecto TX-<fecha>-<aleatorio>.
        #[arg(long)]
        id: Option<String>,
    },
    /// Verifica una licencia (archivo o `-` para la entrada estándar).
    Verify {
        file: PathBuf,
        /// Llave pública en base64; sin ella, la embebida al compilar esta herramienta.
        #[arg(long)]
        pubkey: Option<String>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Keygen { out } => {
            if out.exists() {
                bail!("{} ya existe: no se sobrescribe una llave", out.display());
            }
            let (seed, public) = generate_keypair();
            write_private(&out, &encode_seed(&seed))?;
            println!("Semilla privada: {}", out.display());
            println!("Llave pública:   {public}");
            println!(
                "Configura TERMX_LICENSE_PUBKEYS={public} como variable del repositorio para las publicaciones."
            );
        }
        Cmd::Pubkey { key } => println!("{}", public_key_of(&read_seed(&key)?)),
        Cmd::Issue {
            key,
            dev,
            licensee,
            email,
            tier,
            seats,
            expires,
            updates_until,
            features,
            id,
        } => {
            let seed = if dev {
                DEV_SEED
            } else {
                read_seed(key.as_ref().expect("clap exige --key"))?
            };
            let date = |s: Option<String>| -> Result<Option<u64>> {
                s.map(|s| parse_date(&s).ok_or_else(|| anyhow!("fecha inválida: {s} (AAAA-MM-DD)")))
                    .transpose()
            };
            let features = features
                .iter()
                .map(|f| {
                    serde_json::from_value::<Feature>(serde_json::Value::String(f.clone()))
                        .map_err(|_| anyhow!("complemento desconocido: {f}"))
                })
                .collect::<Result<Vec<_>>>()?;
            let issued = now();
            let data = LicenseData {
                v: 1,
                id: id.unwrap_or_else(|| {
                    format!(
                        "TX-{}-{:06}",
                        format_date(issued).replace('-', ""),
                        issued % 1_000_000
                    )
                }),
                licensee,
                email,
                tier,
                seats,
                issued,
                expires: date(expires)?,
                updates_until: date(updates_until)?,
                features,
            };
            println!("{}", issue(&seed, &data));
        }
        Cmd::Verify { file, pubkey } => {
            let text = if file.as_os_str() == "-" {
                std::io::read_to_string(std::io::stdin())?
            } else {
                std::fs::read_to_string(&file)
                    .with_context(|| format!("no se pudo leer {}", file.display()))?
            };
            let verifier = match &pubkey {
                Some(k) => Verifier::from_base64([k.as_str()])?,
                None => Verifier::embedded(),
            };
            let lic = verifier.verify(&text)?;
            let d = &lic.data;
            let gate = Gate::new(Some(lic.clone()), now(), 0);
            println!(
                "Firma válida{}",
                if verifier.is_dev() {
                    " (llave de DESARROLLO)"
                } else {
                    ""
                }
            );
            println!("  id:            {}", d.id);
            println!("  titular:       {}", d.licensee);
            if let Some(e) = &d.email {
                println!("  correo:        {e}");
            }
            println!(
                "  nivel:         {}  ·  puestos: {}",
                d.tier.as_str(),
                d.seats
            );
            println!("  emitida:       {}", format_date(d.issued));
            println!(
                "  caduca:        {}",
                d.expires.map_or("nunca".into(), format_date)
            );
            println!(
                "  actualiz. hasta: {}",
                d.updates_until.map_or("todas".into(), format_date)
            );
            println!(
                "  estado hoy:    {:?} → nivel efectivo {}",
                gate.status().unwrap(),
                gate.tier().as_str()
            );
        }
    }
    Ok(())
}

fn read_seed(path: &PathBuf) -> Result<[u8; 32]> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("no se pudo leer {}", path.display()))?;
    parse_seed(&text).ok_or_else(|| anyhow!("{} no contiene una semilla válida", path.display()))
}

fn write_private(path: &PathBuf, text: &str) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    writeln!(f, "{text}")?;
    Ok(())
}
