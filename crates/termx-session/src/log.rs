//! Registro de sesión en disco con marcas de tiempo.
//!
//! ```text
//!  bucle de salida ──try_send(hora, bytes)──► mpsc(1024) ──► hilo de bloqueo ──► archivo
//! ```
//!
//! La hora se toma cuando llega el dato, no cuando se escribe. El archivo es texto plano:
//! se quitan las secuencias ANSI y los `\r`, y cada línea empieza con
//! `[2026-12-18 06:30:44.123] `. Si el disco no da abasto, se descartan datos del log
//! (y se anota cuántos), nunca de la pantalla.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use termx_fingerprint::AnsiStripper;
use tokio::sync::mpsc;

pub use crate::logname::{
    DEFAULT_FILE_NAME, DEFAULT_TIMESTAMP, LogNameError, NameVars, StampFormat, render_name,
    render_path, sanitize,
};

/// Qué hacer si el archivo ya existe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnExists {
    /// `nombre-2.log`, `nombre-3.log`… (nunca mezcla dos sesiones).
    #[default]
    Unique,
    /// Seguir escribiendo al final.
    Append,
    /// Empezar de cero.
    Overwrite,
}

/// Fin de línea en el archivo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
}

/// Configuración completa del log. Es lo que se guarda como ajuste global
/// (`logging.json`); carpetas y sesiones pueden cambiar cada campo por separado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LogConfig {
    /// Registrar todas las sesiones salvo que su perfil diga lo contrario.
    pub enabled: bool,
    /// Carpeta de logs; vacía = la de TermX.
    pub dir: String,
    /// Plantilla del nombre (ver [`crate::logname`]).
    pub file_name: String,
    /// Regex opcional que se aplica al nombre generado…
    pub name_regex: String,
    /// …y su reemplazo (`$1`, `${nombre}`).
    pub name_replace: String,
    /// Prefijo con fecha y hora en cada línea.
    pub timestamps: bool,
    pub timestamp_format: String,
    /// Guardar los códigos de terminal (colores, cursor) tal cual en vez de texto plano.
    pub raw: bool,
    /// Líneas propias de TermX (`--- TermX: conectado…`, `--- sesión cerrada`).
    pub notes: bool,
    pub line_ending: LineEnding,
    pub on_exists: OnExists,
    /// Al pasar de este tamaño se sigue en un archivo nuevo. 0 = sin límite.
    pub max_size_mb: u32,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dir: String::new(),
            file_name: DEFAULT_FILE_NAME.into(),
            name_regex: String::new(),
            name_replace: String::new(),
            timestamps: true,
            timestamp_format: DEFAULT_TIMESTAMP.into(),
            raw: false,
            notes: true,
            line_ending: LineEnding::Lf,
            on_exists: OnExists::Unique,
            max_size_mb: 0,
        }
    }
}

impl LogConfig {
    /// Lee `logging.json`; si no existe o está dañado, valores por defecto.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(tmp, path)
    }

    /// Comprueba plantilla y regex con datos de ejemplo.
    pub fn validate(&self) -> Result<(), LogNameError> {
        self.preview(&NameVars::default(), Local::now()).map(|_| ())
    }

    /// Nombre que saldría para estos datos (para la vista previa de la UI).
    pub fn preview(&self, vars: &NameVars, at: DateTime<Local>) -> Result<PathBuf, LogNameError> {
        render_name(&self.file_name, self.rewrite(), vars, at)
    }

    fn rewrite(&self) -> Option<(&str, &str)> {
        Some((self.name_regex.as_str(), self.name_replace.as_str()))
    }

    /// Opciones listas para abrir el log dentro de `dir`.
    pub fn options(&self, dir: &Path, vars: &NameVars) -> Result<LogOptions, LogNameError> {
        let at = Local::now();
        Ok(LogOptions {
            path: render_path(dir, &self.file_name, self.rewrite(), vars, at)?,
            timestamps: self.timestamps,
            format: LogFormat {
                stamp: StampFormat::parse(if self.timestamp_format.is_empty() {
                    DEFAULT_TIMESTAMP
                } else {
                    &self.timestamp_format
                }),
                raw: self.raw,
                notes: self.notes,
                line_ending: self.line_ending,
                on_exists: self.on_exists,
                max_bytes: u64::from(self.max_size_mb) * 1024 * 1024,
            },
        })
    }
}

/// Cómo se escribe el archivo.
#[derive(Debug, Clone)]
pub struct LogFormat {
    pub stamp: StampFormat,
    pub raw: bool,
    pub notes: bool,
    pub line_ending: LineEnding,
    pub on_exists: OnExists,
    /// 0 = sin límite.
    pub max_bytes: u64,
}

impl Default for LogFormat {
    fn default() -> Self {
        Self {
            stamp: StampFormat::default(),
            raw: false,
            notes: true,
            line_ending: LineEnding::Lf,
            on_exists: OnExists::Unique,
            max_bytes: 0,
        }
    }
}

/// Dónde y cómo registrar.
#[derive(Debug, Clone)]
pub struct LogOptions {
    pub path: PathBuf,
    /// Prefijo de fecha y hora en cada línea.
    pub timestamps: bool,
    pub format: LogFormat,
}

impl LogOptions {
    /// `dir/nombre_20261218-063044.log`, con el nombre saneado para cualquier SO.
    pub fn in_dir(dir: &Path, session_name: &str, timestamps: bool) -> Self {
        let cfg = LogConfig {
            timestamps,
            ..LogConfig::default()
        };
        let vars = NameVars {
            session: session_name.into(),
            ..NameVars::default()
        };
        cfg.options(dir, &vars).unwrap_or_else(|_| Self {
            path: dir.join("session.log"),
            timestamps,
            format: LogFormat::default(),
        })
    }
}

enum Msg {
    Data(DateTime<Local>, Bytes),
    Note(DateTime<Local>, String),
}

/// Extremo de escritura del log. Soltarlo cierra el archivo tras vaciar la cola.
pub struct SessionLogger {
    tx: mpsc::Sender<Msg>,
    dropped: Arc<AtomicU64>,
    path: PathBuf,
    notes: bool,
}

impl SessionLogger {
    /// Abre el archivo (según [`OnExists`]) y lanza el escritor en un hilo de bloqueo.
    pub fn start(opts: &LogOptions) -> std::io::Result<Self> {
        if let Some(dir) = opts.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let fmt = opts.format.clone();
        let (file, path) = open_log(&opts.path, fmt.on_exists)?;
        let written = file.metadata().map(|m| m.len()).unwrap_or(0);
        let (tx, rx) = mpsc::channel(1024);
        let dropped = Arc::new(AtomicU64::new(0));
        let writer = Writer {
            out: BufWriter::new(file),
            base: opts.path.clone(),
            strip: AnsiStripper::default(),
            timestamps: opts.timestamps,
            line_start: true,
            line_no: 0,
            written,
            dropped: dropped.clone(),
            fmt,
        };
        tokio::task::spawn_blocking(move || writer.run(rx));
        Ok(Self {
            tx,
            dropped,
            path,
            notes: opts.format.notes,
        })
    }

    /// Primer archivo del log (si se divide por tamaño, los siguientes son `-2`, `-3`…).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Nunca espera: si la cola está llena, cuenta los bytes perdidos.
    pub fn record(&self, data: &Bytes) {
        if self
            .tx
            .try_send(Msg::Data(Local::now(), data.clone()))
            .is_err()
        {
            self.dropped.fetch_add(data.len() as u64, Ordering::Relaxed);
        }
    }

    /// Línea propia de TermX (`--- conectado a …`, `--- sesión cerrada`), si el
    /// formato las incluye.
    pub fn note(&self, text: impl Into<String>) {
        if self.notes {
            let _ = self.tx.try_send(Msg::Note(Local::now(), text.into()));
        }
    }
}

fn open_log(path: &Path, mode: OnExists) -> std::io::Result<(File, PathBuf)> {
    match mode {
        OnExists::Unique => open_unique(path),
        OnExists::Append => Ok((
            OpenOptions::new().create(true).append(true).open(path)?,
            path.to_path_buf(),
        )),
        OnExists::Overwrite => Ok((File::create(path)?, path.to_path_buf())),
    }
}

/// Crea `ruta`, o `ruta-2`, `ruta-3`… si ya existe.
fn open_unique(path: &Path) -> std::io::Result<(File, PathBuf)> {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..1000 {
        let candidate = if n == 1 {
            path.to_path_buf()
        } else {
            path.with_file_name(format!("{stem}-{n}{ext}"))
        };
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(f) => return Ok((f, candidate)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "demasiados logs con el mismo nombre",
    ))
}

struct Writer {
    out: BufWriter<File>,
    /// Ruta de la plantilla, para el siguiente archivo al dividir por tamaño.
    base: PathBuf,
    strip: AnsiStripper,
    timestamps: bool,
    line_start: bool,
    line_no: u64,
    /// Bytes en el archivo actual.
    written: u64,
    dropped: Arc<AtomicU64>,
    fmt: LogFormat,
}

impl Writer {
    fn run(mut self, mut rx: mpsc::Receiver<Msg>) {
        let mut plain = Vec::with_capacity(4096);
        while let Some(msg) = rx.blocking_recv() {
            let lost = self.dropped.swap(0, Ordering::Relaxed);
            let res = (|| -> std::io::Result<()> {
                if lost > 0 {
                    self.note(
                        Local::now(),
                        &format!("--- {lost} bytes no registrados (disco lento)"),
                    )?;
                }
                match msg {
                    Msg::Data(at, bytes) => {
                        if self.fmt.raw {
                            self.write_text(at, &bytes)?;
                        } else {
                            plain.clear();
                            self.strip.feed(&bytes, &mut plain);
                            let chunk = std::mem::take(&mut plain);
                            self.write_text(at, &chunk)?;
                            plain = chunk;
                        }
                    }
                    Msg::Note(at, text) => self.note(at, &text)?,
                }
                // Vaciar al disco cuando no queda nada en cola: barato y el log está al día.
                if rx.is_empty() {
                    self.out.flush()?;
                }
                Ok(())
            })();
            if let Err(e) = res {
                tracing::warn!(error = %e, "no se pudo escribir el log de sesión; se detiene");
                return;
            }
        }
        let _ = self.out.flush();
    }

    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.written += bytes.len() as u64;
        self.out.write_all(bytes)
    }

    fn newline(&mut self) -> std::io::Result<()> {
        match self.fmt.line_ending {
            LineEnding::Lf => self.put(b"\n")?,
            LineEnding::Crlf => self.put(b"\r\n")?,
        }
        self.line_start = true;
        self.rotate_if_full()
    }

    /// Al cerrar una línea que pasa del límite, sigue en `nombre-2.log`, `-3`…
    fn rotate_if_full(&mut self) -> std::io::Result<()> {
        if self.fmt.max_bytes == 0 || self.written < self.fmt.max_bytes {
            return Ok(());
        }
        self.out.flush()?;
        let (file, _) = open_unique(&self.base)?;
        self.out = BufWriter::new(file);
        self.written = 0;
        Ok(())
    }

    fn start_line(&mut self, at: DateTime<Local>) -> std::io::Result<()> {
        self.line_no += 1;
        if self.timestamps {
            let stamp = self.fmt.stamp.render(&at, self.line_no);
            self.put(stamp.as_bytes())?;
        }
        self.line_start = false;
        Ok(())
    }

    fn write_text(&mut self, at: DateTime<Local>, text: &[u8]) -> std::io::Result<()> {
        let raw = self.fmt.raw;
        let mut run = 0; // inicio del tramo pendiente de copiar
        for i in 0..text.len() {
            let b = text[i];
            let skip = !raw && (b == b'\r' || b == 0x07);
            if b == b'\n' || skip {
                if run < i {
                    self.put_run(at, &text[run..i])?;
                }
                run = i + 1;
                if b == b'\n' {
                    // En crudo el `\r` del equipo ya va en el tramo; no duplicarlo.
                    if raw {
                        self.put(b"\n")?;
                        self.line_start = true;
                        self.rotate_if_full()?;
                    } else {
                        self.newline()?;
                    }
                }
            }
        }
        if run < text.len() {
            self.put_run(at, &text[run..])?;
        }
        Ok(())
    }

    /// Tramo sin saltos de línea.
    fn put_run(&mut self, at: DateTime<Local>, run: &[u8]) -> std::io::Result<()> {
        if self.line_start {
            self.start_line(at)?;
        }
        self.put(run)
    }

    fn note(&mut self, at: DateTime<Local>, text: &str) -> std::io::Result<()> {
        if !self.line_start {
            self.newline()?;
        }
        // Con marcas de tiempo, el mismo formato que las líneas; sin ellas, la nota lleva
        // la fecha completa igualmente (es lo único que la sitúa en el tiempo).
        let stamp = if self.timestamps {
            self.line_no += 1;
            self.fmt.stamp.render(&at, self.line_no)
        } else {
            at.format("[%Y-%m-%d %H:%M:%S%.3f] ").to_string()
        };
        self.put(stamp.as_bytes())?;
        self.put(text.as_bytes())?;
        self.newline()
    }
}
