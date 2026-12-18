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
use termx_fingerprint::AnsiStripper;
use tokio::sync::mpsc;

/// Dónde y cómo registrar.
#[derive(Debug, Clone)]
pub struct LogOptions {
    pub path: PathBuf,
    /// Prefijo `[fecha hora.ms]` en cada línea.
    pub timestamps: bool,
}

impl LogOptions {
    /// `dir/nombre_20261218-063044.log`, con el nombre saneado para cualquier SO.
    pub fn in_dir(dir: &Path, session_name: &str, timestamps: bool) -> Self {
        let safe: String = session_name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        Self {
            path: dir.join(format!("{safe}_{stamp}.log")),
            timestamps,
        }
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
}

impl SessionLogger {
    /// Abre (en modo añadir) el archivo y lanza el escritor en un hilo de bloqueo.
    pub fn start(opts: &LogOptions) -> std::io::Result<Self> {
        if let Some(dir) = opts.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Nunca mezclar dos sesiones en un archivo (dos paneles abiertos en el mismo segundo).
        let (file, path) = open_unique(&opts.path)?;
        let (tx, rx) = mpsc::channel(1024);
        let dropped = Arc::new(AtomicU64::new(0));
        let writer = Writer {
            out: BufWriter::new(file),
            strip: AnsiStripper::default(),
            timestamps: opts.timestamps,
            line_start: true,
            dropped: dropped.clone(),
        };
        tokio::task::spawn_blocking(move || writer.run(rx));
        Ok(Self { tx, dropped, path })
    }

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

    /// Línea propia de TermX (`--- conectado a …`, `--- sesión cerrada`).
    pub fn note(&self, text: impl Into<String>) {
        let _ = self.tx.try_send(Msg::Note(Local::now(), text.into()));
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
    strip: AnsiStripper,
    timestamps: bool,
    line_start: bool,
    dropped: Arc<AtomicU64>,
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
                        plain.clear();
                        self.strip.feed(&bytes, &mut plain);
                        let stamp = self.stamp(at);
                        let chunk = std::mem::take(&mut plain);
                        self.write_text(&stamp, &chunk)?;
                        plain = chunk;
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

    fn stamp(&self, at: DateTime<Local>) -> String {
        if self.timestamps {
            at.format("[%Y-%m-%d %H:%M:%S%.3f] ").to_string()
        } else {
            String::new()
        }
    }

    fn write_text(&mut self, stamp: &str, text: &[u8]) -> std::io::Result<()> {
        for &b in text {
            match b {
                b'\r' | 0x07 => {}
                b'\n' => {
                    self.out.write_all(b"\n")?;
                    self.line_start = true;
                }
                _ => {
                    if self.line_start {
                        self.out.write_all(stamp.as_bytes())?;
                        self.line_start = false;
                    }
                    self.out.write_all(&[b])?;
                }
            }
        }
        Ok(())
    }

    fn note(&mut self, at: DateTime<Local>, text: &str) -> std::io::Result<()> {
        if !self.line_start {
            self.out.write_all(b"\n")?;
        }
        let stamp = at.format("[%Y-%m-%d %H:%M:%S%.3f] ");
        writeln!(self.out, "{stamp}{text}")?;
        self.line_start = true;
        Ok(())
    }
}
