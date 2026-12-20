//! # termx-local
//!
//! Terminal local: la shell del propio equipo (PowerShell, cmd, WSL o Git Bash en Windows;
//! la shell del usuario en macOS y Linux) dentro de un PTY, como la pestaña local de
//! MobaXterm. Sirve para lo que no es una sesión remota (`ping`, `tracert`, scripts) y como
//! punto de partida: la UI intercepta `ssh`, `telnet` y `serial` escritos ahí y los abre en
//! una pestaña de TermX con bóveda, detección de fabricante y resaltado.
//!
//! `portable-pty` (ConPTY en Windows, `openpty` en Unix) es bloqueante, así que la lectura,
//! la escritura y la espera del proceso van en hilos propios y hablan con Tokio por canales,
//! con los mismos [`TermEvent`] que SSH, Telnet y serie.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use termx_core::TermEvent;
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    #[error("no se pudo abrir la terminal local ({program}): {message}")]
    Spawn { program: String, message: String },
    #[error("la terminal local está cerrada")]
    Closed,
}

pub type Result<T> = std::result::Result<T, LocalError>;

/// Shell que se puede abrir en este equipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellInfo {
    /// Identificador estable que guarda la UI (`pwsh`, `cmd`, `wsl`, `/bin/zsh`…).
    pub id: String,
    /// Nombre para mostrar (`PowerShell 7`, `cmd`, `zsh`…).
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
}

/// Qué shell abrir y dónde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalConfig {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    /// Carpeta inicial; `None` = carpeta personal del usuario.
    pub cwd: Option<PathBuf>,
}

impl From<ShellInfo> for LocalConfig {
    fn from(s: ShellInfo) -> Self {
        Self {
            name: s.name,
            program: s.program,
            args: s.args,
            cwd: None,
        }
    }
}

impl LocalConfig {
    /// La shell con ese `id` (de [`available_shells`]) o, si no existe o no se pide, la primera.
    pub fn from_id(id: Option<&str>) -> Self {
        let shells = available_shells();
        let pick = id
            .and_then(|id| shells.iter().find(|s| s.id == id).cloned())
            .or_else(|| shells.into_iter().next())
            .unwrap_or_else(fallback_shell);
        pick.into()
    }

    /// `PowerShell 7 · local`.
    pub fn describe(&self) -> String {
        format!("{} · local", self.name)
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

/// Busca un ejecutable en el `PATH`.
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn shell(id: &str, name: &str, program: impl AsRef<Path>, args: &[&str]) -> ShellInfo {
    ShellInfo {
        id: id.into(),
        name: name.into(),
        program: program.as_ref().display().to_string(),
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

fn fallback_shell() -> ShellInfo {
    if cfg!(windows) {
        shell("cmd", "cmd", "cmd.exe", &[])
    } else {
        shell("/bin/sh", "sh", "/bin/sh", &[])
    }
}

/// Shells instaladas, la predeterminada primero. Nunca falla: como mínimo devuelve `cmd.exe`
/// o `/bin/sh`.
pub fn available_shells() -> Vec<ShellInfo> {
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Some(p) = which("pwsh.exe") {
            out.push(shell("pwsh", "PowerShell 7", p, &["-NoLogo"]));
        }
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32");
        out.push(shell(
            "powershell",
            "Windows PowerShell",
            system.join(r"WindowsPowerShell\v1.0\powershell.exe"),
            &["-NoLogo"],
        ));
        out.push(shell("cmd", "cmd", system.join("cmd.exe"), &[]));
        let wsl = system.join("wsl.exe");
        if wsl.is_file() {
            out.push(shell("wsl", "WSL", wsl, &[]));
        }
        for base in ["ProgramFiles", "ProgramW6432"] {
            if let Some(dir) = std::env::var_os(base) {
                let bash = PathBuf::from(dir).join(r"Git\bin\bash.exe");
                if bash.is_file() && !out.iter().any(|s| s.id == "gitbash") {
                    out.push(shell("gitbash", "Git Bash", bash, &["--login", "-i"]));
                }
            }
        }
    } else {
        let mut paths: Vec<String> = Vec::new();
        if let Some(sh) = std::env::var_os("SHELL") {
            paths.push(sh.to_string_lossy().into_owned());
        }
        if let Ok(list) = std::fs::read_to_string("/etc/shells") {
            paths.extend(
                list.lines()
                    .map(str::trim)
                    .filter(|l| l.starts_with('/'))
                    .map(str::to_string),
            );
        }
        for p in paths {
            let path = Path::new(&p);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Sin duplicados (/bin/bash y /usr/bin/bash) ni shells de "sin acceso".
            if name.is_empty()
                || name.contains("nologin")
                || !path.is_file()
                || out.iter().any(|s: &ShellInfo| s.name == name)
            {
                continue;
            }
            out.push(shell(&p, &name, path, &["-l"]));
        }
    }
    if out.is_empty() {
        out.push(fallback_shell());
    }
    out
}

/// Escritor clonable: teclado hacia la shell y cambios de tamaño del PTY.
#[derive(Clone)]
pub struct LocalWriter {
    tx: mpsc::Sender<Vec<u8>>,
    master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
}

impl LocalWriter {
    pub async fn write(&self, data: &[u8]) -> Result<()> {
        self.tx
            .send(data.to_vec())
            .await
            .map_err(|_| LocalError::Closed)
    }

    pub fn resize(&self, cols: u32, rows: u32) -> Result<()> {
        let master = self.master.lock().map_err(|_| LocalError::Closed)?;
        let master = master.as_ref().ok_or(LocalError::Closed)?;
        master
            .resize(size(cols, rows))
            .map_err(|_| LocalError::Closed)
    }
}

/// Termina la shell desde otra tarea.
#[derive(Clone)]
pub struct LocalCloser {
    killer: Arc<Mutex<Box<dyn ChildKiller + Send + Sync>>>,
}

impl LocalCloser {
    pub fn close(&self) {
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
    }
}

/// Shell abierta.
pub struct LocalSession {
    pub events: mpsc::Receiver<TermEvent>,
    pub writer: LocalWriter,
    closer: LocalCloser,
}

impl LocalSession {
    pub fn closer(&self) -> LocalCloser {
        self.closer.clone()
    }
}

fn size(cols: u32, rows: u32) -> PtySize {
    PtySize {
        cols: cols.clamp(1, u16::MAX as u32) as u16,
        rows: rows.clamp(1, u16::MAX as u32) as u16,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Abre la shell en un PTY de `cols`×`rows`.
pub fn open(cfg: &LocalConfig, cols: u32, rows: u32) -> Result<LocalSession> {
    let spawn_err = |e: &dyn std::fmt::Display| LocalError::Spawn {
        program: cfg.program.clone(),
        message: e.to_string(),
    };
    let pair = native_pty_system()
        .openpty(size(cols, rows))
        .map_err(|e| spawn_err(&e))?;
    let mut cmd = CommandBuilder::new(&cfg.program);
    cmd.args(&cfg.args);
    if let Some(dir) = cfg.cwd.clone().or_else(home_dir) {
        cmd.cwd(dir);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "TermX");
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| spawn_err(&e))?;
    // El esclavo solo lo necesita el proceso hijo: soltarlo aquí hace que el lector vea EOF
    // cuando la shell termina (en Unix).
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| spawn_err(&e))?;
    let mut pty_writer = pair.master.take_writer().map_err(|e| spawn_err(&e))?;
    let killer = Arc::new(Mutex::new(child.clone_killer()));
    let master = Arc::new(Mutex::new(Some(pair.master)));

    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
    let (ev_tx, ev_rx) = mpsc::channel::<TermEvent>(256);

    std::thread::Builder::new()
        .name("termx-local-write".into())
        .spawn(move || {
            while let Some(b) = out_rx.blocking_recv() {
                if pty_writer.write_all(&b).is_err() || pty_writer.flush().is_err() {
                    break;
                }
            }
        })
        .map_err(|e| spawn_err(&e))?;

    let data_tx = ev_tx.clone();
    let reader_thread = std::thread::Builder::new()
        .name("termx-local-read".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => return,
                    Ok(n) => {
                        if data_tx
                            .blocking_send(TermEvent::Data(Bytes::copy_from_slice(&buf[..n])))
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // En Linux, EIO = la shell terminó y el esclavo se cerró.
                    Err(_) => return,
                }
            }
        })
        .map_err(|e| spawn_err(&e))?;

    let master_wait = master.clone();
    std::thread::Builder::new()
        .name("termx-local-wait".into())
        .spawn(move || {
            let status = child.wait().ok().map(|s| s.exit_code());
            // Lo que la shell escribió antes de salir tiene que llegar antes que el cierre.
            // En Windows el lector no ve EOF hasta soltar el maestro (ConPTY): se suelta tras
            // un margen breve.
            for _ in 0..20 {
                if reader_thread.is_finished() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if let Ok(mut m) = master_wait.lock() {
                m.take();
            }
            let _ = ev_tx.blocking_send(TermEvent::Closed {
                exit_status: status,
                clean: true,
            });
        })
        .map_err(|e| spawn_err(&e))?;

    Ok(LocalSession {
        events: ev_rx,
        writer: LocalWriter { tx: out_tx, master },
        closer: LocalCloser { killer },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_always_a_shell() {
        let shells = available_shells();
        assert!(!shells.is_empty());
        let first = LocalConfig::from_id(None);
        assert_eq!(first.program, shells[0].program);
        // Un id que no existe cae en la predeterminada.
        assert_eq!(
            LocalConfig::from_id(Some("no-existe")).program,
            first.program
        );
    }

    #[test]
    fn missing_program_is_a_spawn_error() {
        let cfg = LocalConfig {
            name: "x".into(),
            program: "/termx/no/existe".into(),
            args: vec![],
            cwd: None,
        };
        assert!(matches!(open(&cfg, 80, 24), Err(LocalError::Spawn { .. })));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn runs_a_command_and_reports_exit_status() {
        let cfg = LocalConfig {
            name: "sh".into(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "read x; printf 'eco:%s' \"$x\"; exit 3".into()],
            cwd: None,
        };
        let mut s = open(&cfg, 100, 30).unwrap();
        s.writer.resize(120, 40).unwrap();
        s.writer.write(b"hola\r").await.unwrap();
        let mut out = Vec::new();
        let status = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match s.events.recv().await {
                    Some(TermEvent::Data(d)) => out.extend_from_slice(&d),
                    Some(TermEvent::Closed { exit_status, .. }) => return exit_status,
                    None => return None,
                }
            }
        })
        .await
        .unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("eco:hola"), "{text}");
        assert_eq!(status, Some(3));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn close_kills_the_shell() {
        let cfg = LocalConfig {
            name: "sh".into(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "sleep 30".into()],
            cwd: None,
        };
        let mut s = open(&cfg, 80, 24).unwrap();
        s.closer().close();
        let closed = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(ev) = s.events.recv().await {
                if matches!(ev, TermEvent::Closed { .. }) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap();
        assert!(closed);
    }
}
