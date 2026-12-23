//! # termx-import
//!
//! Lee las sesiones guardadas de otros clientes y las convierte en ajustes de TermX:
//!
//! | Origen     | Entrada                                                                  |
//! |------------|--------------------------------------------------------------------------|
//! | OpenSSH    | `~/.ssh/config` (con `Include`, comodines y `Match all/host`)            |
//! | PuTTY      | `.reg` exportado, `~/.putty/sessions` o el registro de Windows           |
//! | MobaXterm  | `.mxtsessions` o `MobaXterm.ini`                                         |
//! | SecureCRT  | XML de "Export Settings", un `.ini` o la carpeta `Config`                |
//!
//! Cada lector produce [`Draft`]s y [`link`] une los bastiones: una sesión apunta a otra del
//! mismo archivo o a un bastión nuevo ([`Imported::gateway`]).
//!
//! **Nunca se leen contraseñas**: ni las cifradas de MobaXterm o SecureCRT ni las llaves
//! privadas. Lo que TermX no puede reproducir (reenvío del agente, SOCKS4…) sale en
//! [`Imported::warnings`] en vez de perderse en silencio.

mod access;
mod link;
mod mobaxterm;
mod putty;
mod securecrt;
mod ssh_config;
mod text;

use std::path::{Path, PathBuf};

use serde::Serialize;
use termx_profiles::{AuthSetting, Protocol, Settings};

use link::{Draft, JumpSpec};

/// Tamaño máximo de un archivo: una exportación de SecureCRT ocupa ~20 KB por sesión.
const MAX_FILE: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("formato no reconocido")]
    Unknown,
    #[error("no hay sesiones que importar")]
    Empty,
    #[error("archivo dañado: {0}")]
    Corrupt(String),
    #[error("el archivo es demasiado grande")]
    TooBig,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ImportError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    SshConfig,
    Putty,
    MobaXterm,
    SecureCrt,
}

/// Algo del archivo que no se importa o que conviene revisar. La UI traduce `code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Warning {
    pub code: &'static str,
    pub detail: String,
}

/// Una sesión lista para crear.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub name: String,
    pub folder: Vec<String>,
    /// Sin `jump`: el id aún no existe, ver [`Self::jump`].
    pub settings: Settings,
    /// Bastión: posición en [`Import::sessions`].
    pub jump: Option<usize>,
    pub notes: String,
    pub warnings: Vec<Warning>,
    /// Bastión que no era una sesión guardada en el origen.
    pub gateway: bool,
}

/// Sesiones de un tipo que TermX no abre (RDP, VNC…).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub kind: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Import {
    pub source: Source,
    pub sessions: Vec<Imported>,
    pub skipped: Vec<Skipped>,
}

/// Lo que devuelve cada lector antes de unir los bastiones.
#[derive(Default)]
struct Parsed {
    drafts: Vec<Draft>,
    skipped: Vec<Skipped>,
}

impl Parsed {
    fn skip(&mut self, kind: &str) {
        match self.skipped.iter_mut().find(|s| s.kind == kind) {
            Some(s) => s.count += 1,
            None => self.skipped.push(Skipped {
                kind: kind.into(),
                count: 1,
            }),
        }
    }

    fn finish(self, source: Source) -> Result<Import> {
        if self.drafts.is_empty() && self.skipped.is_empty() {
            return Err(ImportError::Empty);
        }
        Ok(Import {
            source,
            sessions: link::link(self.drafts),
            skipped: self.skipped,
        })
    }
}

/// Lee un archivo o una carpeta; el formato se deduce del contenido, no del nombre.
pub fn read_path(path: &Path) -> Result<Import> {
    if path.is_dir() {
        return read_dir(path);
    }
    let text = read_text(path)?;
    match sniff(&text) {
        Some(Format::SshConfig) => ssh_config::parse(&text, path).finish(Source::SshConfig),
        Some(Format::PuttyReg) => putty::parse_reg(&text).finish(Source::Putty),
        Some(Format::PuttyFile) => {
            let mut out = Parsed::default();
            putty::parse_file(&file_name(path), &text, &mut out);
            out.finish(Source::Putty)
        }
        Some(Format::MobaXterm) => mobaxterm::parse(&text).finish(Source::MobaXterm),
        Some(Format::SecureCrtXml) => securecrt::parse_xml(&text)?.finish(Source::SecureCrt),
        Some(Format::SecureCrtIni) => {
            let mut out = Parsed::default();
            let firewalls = securecrt::firewalls_near(path);
            securecrt::parse_ini(&file_stem(path), Vec::new(), &text, &firewalls, &mut out);
            out.finish(Source::SecureCrt)
        }
        None => Err(ImportError::Unknown),
    }
}

/// ¿Parece un archivo de otro cliente? Sirve para distinguir un `.txt` de un CSV.
pub fn recognizes(path: &Path) -> bool {
    path.is_dir() || read_text(path).is_ok_and(|t| sniff(&t).is_some())
}

fn read_dir(dir: &Path) -> Result<Import> {
    if let Some(root) = securecrt::sessions_root(dir) {
        return securecrt::read_dir(&root)?.finish(Source::SecureCrt);
    }
    let out = putty::read_dir(dir)?;
    if out.drafts.is_empty() && out.skipped.is_empty() {
        return Err(ImportError::Unknown);
    }
    out.finish(Source::Putty)
}

enum Format {
    SshConfig,
    PuttyReg,
    PuttyFile,
    MobaXterm,
    SecureCrtXml,
    SecureCrtIni,
}

fn sniff(text: &str) -> Option<Format> {
    let head = text.trim_start();
    if head.starts_with("Windows Registry Editor") || head.starts_with("REGEDIT4") {
        return Some(Format::PuttyReg);
    }
    if head.starts_with('<') {
        return text.contains("<VanDyke").then_some(Format::SecureCrtXml);
    }
    let mut lines = text.lines().map(str::trim);
    if lines.clone().any(|l| l.starts_with("[Bookmarks")) {
        return Some(Format::MobaXterm);
    }
    if lines
        .clone()
        .any(|l| l.starts_with("S:\"Protocol Name\"=") || l.starts_with("S:\"Hostname\"="))
    {
        return Some(Format::SecureCrtIni);
    }
    if lines.clone().any(|l| l.starts_with("HostName="))
        && lines.clone().any(|l| l.starts_with("PortNumber="))
    {
        return Some(Format::PuttyFile);
    }
    lines
        .any(|l| {
            ssh_config::directive(l).is_some_and(|(k, v)| {
                matches!(k.as_str(), "host" | "match" | "include") && !v.is_empty()
            })
        })
        .then_some(Format::SshConfig)
}

fn read_text(path: &Path) -> Result<String> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(ImportError::TooBig);
    }
    Ok(text::decode(&std::fs::read(path)?))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Sesiones de otro cliente encontradas en este equipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub source: Source,
    /// Ruta para [`read_path`], o [`PUTTY_REGISTRY`].
    pub path: String,
    pub count: usize,
}

/// "Ruta" especial: las sesiones de PuTTY en el registro de Windows.
pub const PUTTY_REGISTRY: &str = "registry:putty";

/// Lee lo que [`detect`] encontró.
pub fn read_found(path: &str) -> Result<Import> {
    if path == PUTTY_REGISTRY {
        return putty::read_registry()?.finish(Source::Putty);
    }
    read_path(Path::new(path))
}

/// Busca los clientes instalados en sus rutas habituales. Lo ilegible se ignora.
pub fn detect() -> Vec<Found> {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let home = text::home();
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(h) = &home {
        paths.push(h.join(".ssh/config"));
        paths.push(h.join(".putty/sessions"));
        paths.push(h.join(".vandyke/SecureCRT/Config"));
        paths.push(h.join("Library/Application Support/VanDyke/SecureCRT/Config"));
        paths.push(h.join("Documents/MobaXterm/MobaXterm.ini"));
    }
    if let Some(a) = var("APPDATA") {
        paths.push(a.join("MobaXterm/MobaXterm.ini"));
        paths.push(a.join("VanDyke/Config"));
    }
    let mut found: Vec<Found> = paths
        .into_iter()
        .filter(|p| p.exists())
        .filter_map(|p| describe(p.display().to_string()))
        .collect();
    if cfg!(windows) {
        found.extend(describe(PUTTY_REGISTRY.into()));
    }
    found
}

fn describe(path: String) -> Option<Found> {
    let import = read_found(&path).ok()?;
    let count = import.sessions.iter().filter(|s| !s.gateway).count();
    (count > 0).then_some(Found {
        source: import.source,
        path,
        count,
    })
}

/// `usuario@host` en el campo de host (PuTTY, SecureCRT): el usuario propio gana.
fn split_user(host: &str, user: Option<String>) -> (String, Option<String>) {
    let host = host.trim();
    match host.rsplit_once('@') {
        Some((u, h)) if !u.is_empty() => (h.into(), user.or_else(|| Some(u.into()))),
        _ => (host.into(), user),
    }
}

fn non_empty(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn key_file(path: String) -> AuthSetting {
    AuthSetting::KeyFile {
        path,
        passphrase_credential_id: None,
        certificate_path: None,
    }
}

/// Puerto solo si no es el del protocolo (así se sigue heredando).
fn port_setting(port: Option<u16>, protocol: Protocol) -> Option<u16> {
    port.filter(|p| *p != 0 && *p != protocol.default_port())
}

fn warning(code: &'static str, detail: impl Into<String>) -> Warning {
    Warning {
        code,
        detail: detail.into(),
    }
}

#[cfg(test)]
mod tests;
