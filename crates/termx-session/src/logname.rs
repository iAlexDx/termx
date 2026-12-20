//! Nombre del archivo de log a partir de una plantilla, al estilo de Xshell.
//!
//! ```text
//!  plantilla "%f/%n_%Y%m%d-%t.log"
//!     │ 1. variables → valores saneados       "Clientes/ACME/rt_01_20261220-14-05-33.log"
//!     │ 2. regex opcional (buscar → reemplazar) sobre ese texto
//!     │ 3. `/` o `\` separan subcarpetas; cada parte se sanea, `..` se descarta
//!     ▼
//!  carpeta de logs / Clientes / ACME / rt_01_20261220-14-05-33.log
//! ```
//!
//! Variables de Xshell: `%n` sesión, `%Y` año, `%m` mes, `%d` día, `%t` hora
//! (`hh-mm-ss`), `%h` hora, `%M` minutos, `%s` segundos. Propias de TermX: `%H` host,
//! `%u` usuario, `%p` puerto, `%P` protocolo, `%f` carpetas del perfil (como
//! subcarpetas) y `%%` para un `%` literal. Una variable desconocida se deja tal cual.
//!
//! El formato de la marca de tiempo usa las mismas variables de fecha y hora, más `%l`
//! (milisegundos) y `%I` (número de línea).

use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Local, Timelike};
use regex::Regex;

/// Plantilla por defecto: el mismo nombre que usaba TermX antes de las plantillas.
pub const DEFAULT_FILE_NAME: &str = "%n_%Y%m%d-%h%M%s.log";
/// `[2026-12-20 14:05:33.123] `
pub const DEFAULT_TIMESTAMP: &str = "[%Y-%m-%d %h:%M:%s.%l] ";

/// Datos de la sesión que pueden ir en el nombre.
#[derive(Debug, Clone, Default)]
pub struct NameVars {
    pub session: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub protocol: String,
    /// Carpetas del árbol, de la raíz hacia la sesión.
    pub folders: Vec<String>,
}

/// Por qué no se pudo armar el nombre. `code()` es lo que traduce la UI.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LogNameError {
    #[error("{0}")]
    BadRegex(String),
    #[error("la plantilla no produce un nombre de archivo")]
    Empty,
}

impl LogNameError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRegex(_) => "logBadRegex",
            Self::Empty => "logEmptyName",
        }
    }
}

/// Reemplaza lo que no sirve en un nombre de archivo de Windows, macOS o Linux.
pub fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.@".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Caracteres prohibidos en una parte de ruta (el texto fijo de la plantilla es más
/// libre que los valores: admite espacios, paréntesis, `+`…).
fn sanitize_literal(part: &str) -> String {
    part.chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim_matches(|c: char| c == ' ' || c == '.')
        .to_string()
}

fn two(n: u32) -> String {
    format!("{n:02}")
}

/// Variables de fecha y hora comunes a nombre y marca de tiempo.
fn time_token(c: char, at: &DateTime<Local>) -> Option<String> {
    Some(match c {
        'Y' => format!("{:04}", at.year()),
        'm' => two(at.month()),
        'd' => two(at.day()),
        'h' => two(at.hour()),
        'M' => two(at.minute()),
        's' => two(at.second()),
        't' => format!("{:02}-{:02}-{:02}", at.hour(), at.minute(), at.second()),
        _ => return None,
    })
}

/// Recorre `%x` en `template` y pregunta a `token` por cada uno.
fn expand(template: &str, mut token: impl FnMut(char) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some(k) => match token(k) {
                Some(v) => out.push_str(&v),
                None => {
                    out.push('%');
                    out.push(k);
                }
            },
            None => out.push('%'),
        }
    }
    out
}

/// Nombre relativo a la carpeta de logs (puede llevar subcarpetas).
pub fn render_name(
    template: &str,
    rewrite: Option<(&str, &str)>,
    vars: &NameVars,
    at: DateTime<Local>,
) -> Result<PathBuf, LogNameError> {
    let template = if template.trim().is_empty() {
        DEFAULT_FILE_NAME
    } else {
        template
    };
    let mut text = expand(template, |k| match k {
        'n' => Some(sanitize(&vars.session)),
        'H' => Some(sanitize(&vars.host)),
        'u' => Some(sanitize(&vars.user)),
        'p' => Some(vars.port.map(|p| p.to_string()).unwrap_or_default()),
        'P' => Some(sanitize(&vars.protocol)),
        'f' => Some(
            vars.folders
                .iter()
                .map(|f| sanitize(f))
                .collect::<Vec<_>>()
                .join("/"),
        ),
        other => time_token(other, &at),
    });
    if let Some((pattern, replace)) = rewrite.filter(|(p, _)| !p.is_empty()) {
        let re = Regex::new(pattern).map_err(|e| LogNameError::BadRegex(e.to_string()))?;
        text = re.replace_all(&text, replace).into_owned();
    }
    let parts: Vec<String> = text
        .split(['/', '\\'])
        .map(sanitize_literal)
        .filter(|p| !p.is_empty() && p != "..")
        .collect();
    if parts.is_empty() {
        return Err(LogNameError::Empty);
    }
    Ok(parts.iter().collect())
}

/// Ruta completa del log: `dir` + nombre de la plantilla.
pub fn render_path(
    dir: &Path,
    template: &str,
    rewrite: Option<(&str, &str)>,
    vars: &NameVars,
    at: DateTime<Local>,
) -> Result<PathBuf, LogNameError> {
    Ok(dir.join(render_name(template, rewrite, vars, at)?))
}

/// Formato de marca de tiempo ya analizado (se usa en cada línea del log).
#[derive(Debug, Clone)]
pub struct StampFormat {
    pieces: Vec<Piece>,
}

#[derive(Debug, Clone)]
enum Piece {
    Text(String),
    Time(char),
    Millis,
    Line,
}

impl StampFormat {
    pub fn parse(template: &str) -> Self {
        let mut pieces = Vec::new();
        let mut text = String::new();
        let mut chars = template.chars();
        let flush = |text: &mut String, pieces: &mut Vec<Piece>| {
            if !text.is_empty() {
                pieces.push(Piece::Text(std::mem::take(text)));
            }
        };
        while let Some(c) = chars.next() {
            if c != '%' {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some(k @ ('Y' | 'm' | 'd' | 'h' | 'M' | 's' | 't')) => {
                    flush(&mut text, &mut pieces);
                    pieces.push(Piece::Time(k));
                }
                Some('l') => {
                    flush(&mut text, &mut pieces);
                    pieces.push(Piece::Millis);
                }
                Some('I') => {
                    flush(&mut text, &mut pieces);
                    pieces.push(Piece::Line);
                }
                Some('%') => text.push('%'),
                Some(k) => {
                    text.push('%');
                    text.push(k);
                }
                None => text.push('%'),
            }
        }
        flush(&mut text, &mut pieces);
        Self { pieces }
    }

    pub fn render(&self, at: &DateTime<Local>, line: u64) -> String {
        let mut out = String::with_capacity(32);
        for p in &self.pieces {
            match p {
                Piece::Text(t) => out.push_str(t),
                Piece::Time(k) => out.push_str(&time_token(*k, at).unwrap_or_default()),
                Piece::Millis => {
                    out.push_str(&format!("{:03}", at.timestamp_subsec_millis() % 1000))
                }
                Piece::Line => out.push_str(&line.to_string()),
            }
        }
        out
    }
}

impl Default for StampFormat {
    fn default() -> Self {
        Self::parse(DEFAULT_TIMESTAMP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 20, 9, 5, 7)
            .unwrap()
            .checked_add_signed(chrono::Duration::milliseconds(42))
            .unwrap()
    }

    fn vars() -> NameVars {
        NameVars {
            session: "rt 01".into(),
            host: "rt01.corp.example.com".into(),
            user: "netops".into(),
            port: Some(22),
            protocol: "ssh".into(),
            folders: vec!["Clientes".into(), "ACME/Norte".into()],
        }
    }

    #[test]
    fn default_template_matches_the_old_name() {
        let p = render_name("", None, &vars(), at()).unwrap();
        assert_eq!(p, PathBuf::from("rt_01_20261220-090507.log"));
    }

    #[test]
    fn xshell_variables() {
        let p = render_name("%n_%Y-%m-%d_%t.log", None, &vars(), at()).unwrap();
        assert_eq!(p, PathBuf::from("rt_01_2026-12-20_09-05-07.log"));
    }

    #[test]
    fn termx_variables_and_subfolders() {
        let p = render_name("%f/%Y-%m/%u@%H_%p_%P.txt", None, &vars(), at()).unwrap();
        let want: PathBuf = [
            "Clientes",
            "ACME_Norte",
            "2026-12",
            "netops@rt01.corp.example.com_22_ssh.txt",
        ]
        .iter()
        .collect();
        assert_eq!(p, want);
    }

    #[test]
    fn regex_rewrites_the_name_with_groups() {
        let p = render_name(
            "%H_%Y%m%d.log",
            Some((r"^([^.]+)\.corp\.example\.com", "$1")),
            &vars(),
            at(),
        )
        .unwrap();
        assert_eq!(p, PathBuf::from("rt01_20261220.log"));
    }

    #[test]
    fn bad_regex_and_empty_names_are_errors() {
        let e = render_name("%n", Some(("(", "")), &vars(), at()).unwrap_err();
        assert_eq!(e.code(), "logBadRegex");
        let e = render_name("%n", Some((".*", "")), &vars(), at()).unwrap_err();
        assert_eq!(e, LogNameError::Empty);
    }

    #[test]
    fn never_escapes_the_log_folder() {
        let p = render_name("../../etc/C:passwd|%%", None, &vars(), at()).unwrap();
        let want: PathBuf = ["etc", "C_passwd_%"].iter().collect();
        assert_eq!(p, want);
        let p = render_name("/abs/%n", None, &vars(), at()).unwrap();
        assert!(p.is_relative());
    }

    #[test]
    fn unknown_tokens_stay_literal() {
        let p = render_name("%n_%q.log", None, &vars(), at()).unwrap();
        assert_eq!(p, PathBuf::from("rt_01_%q.log"));
    }

    #[test]
    fn stamp_format() {
        let f = StampFormat::default();
        assert_eq!(f.render(&at(), 1), "[2026-12-20 09:05:07.042] ");
        let f = StampFormat::parse("%I %h:%M:%s %% ");
        assert_eq!(f.render(&at(), 12), "12 09:05:07 % ");
    }
}
