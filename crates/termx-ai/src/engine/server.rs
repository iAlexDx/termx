//! Proceso `llama-server` gestionado por TermX.
//!
//! * Escucha solo en `127.0.0.1`, en un puerto libre elegido al arrancar.
//! * Vive mientras la IA está encendida: apagarla mata el proceso y libera toda su memoria.
//! * Su salida va a un archivo de registro; si no arranca, el error incluye las últimas líneas.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::process::{Child, Command};

use super::EngineError;

/// Nombre del ejecutable del motor en esta plataforma.
pub const SERVER_EXE: &str = if cfg!(windows) {
    "llama-server.exe"
} else {
    "llama-server"
};

/// Carpeta, dentro de los recursos de la app, con el motor de esta plataforma
/// (`engine/<os>-<arch>`). La rellena `apps/desktop/scripts/fetch-engine.mjs`.
pub fn platform_dir() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Busca el motor: primero `TERMX_LLAMA_SERVER` (desarrollo y pruebas), luego
/// `<raíz>/engine/<os>-<arch>/llama-server` en cada raíz candidata. En macOS el motor va
/// como ejecutable auxiliar junto al de la app (`Contents/MacOS/llama-server`), firmado con ella.
pub fn find_server(roots: &[PathBuf]) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TERMX_LLAMA_SERVER") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    roots
        .iter()
        .flat_map(|r| {
            let bundled = r.join("engine").join(platform_dir()).join(SERVER_EXE);
            let sidecar = cfg!(target_os = "macos").then(|| r.join(SERVER_EXE));
            std::iter::once(bundled).chain(sidecar)
        })
        .find(|p| p.is_file())
}

/// Cómo arrancar el motor integrado.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub server: PathBuf,
    pub model: PathBuf,
    /// Contexto en tokens.
    pub ctx_size: u32,
    /// Hilos de CPU; `None` = los que decida llama.cpp.
    pub threads: Option<usize>,
    /// Capas en GPU (Metal/Vulkan); 0 = solo CPU. Si no hay GPU, llama.cpp usa la CPU.
    pub gpu_layers: u32,
    /// Registro del proceso.
    pub log: PathBuf,
    /// Tiempo máximo hasta que el modelo responde a `/health`.
    pub start_timeout: Duration,
}

impl EngineConfig {
    pub fn new(server: PathBuf, model: PathBuf, log: PathBuf) -> Self {
        Self {
            server,
            model,
            ctx_size: 8192,
            threads: None,
            gpu_layers: 99,
            log,
            start_timeout: Duration::from_secs(180),
        }
    }

    /// Nombre con el que el servidor publica el modelo (`/v1/models`).
    pub fn alias(&self) -> String {
        self.model
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "termx".into())
    }

    fn args(&self, port: u16) -> Vec<String> {
        let mut a = vec![
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string(),
            "--model".into(),
            self.model.to_string_lossy().into_owned(),
            "--alias".into(),
            self.alias(),
            "--ctx-size".into(),
            self.ctx_size.to_string(),
            "--n-gpu-layers".into(),
            self.gpu_layers.to_string(),
            // Plantilla de chat del propio modelo; sin «pensar» en voz alta (Qwen3 y similares):
            // el copiloto espera la respuesta directa.
            "--jinja".into(),
            "--reasoning-budget".into(),
            "0".into(),
        ];
        if let Some(t) = self.threads {
            a.push("--threads".into());
            a.push(t.to_string());
        }
        a
    }
}

/// Motor en marcha. Al soltarlo se mata el proceso.
pub struct ManagedEngine {
    child: Child,
    base_url: String,
    alias: String,
    pid_file: PathBuf,
}

impl std::fmt::Debug for ManagedEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManagedEngine")
            .field("base_url", &self.base_url)
            .field("alias", &self.alias)
            .finish()
    }
}

/// Un puerto libre. Queda suelto hasta que el motor lo abre, así que no se repite ninguno de
/// los últimos: si dos motores arrancan a la vez con el mismo, el que muere parece vivo porque
/// a `/health` le contesta el otro.
fn free_port() -> std::io::Result<u16> {
    const REMEMBERED: usize = 1_024;
    static RECENT: Mutex<VecDeque<u16>> = Mutex::new(VecDeque::new());
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = l.local_addr()?.port();
        if !recent.contains(&port) {
            if recent.len() == REMEMBERED {
                recent.pop_front();
            }
            recent.push_back(port);
            return Ok(port);
        }
    }
}

/// Últimas líneas del registro, para explicar por qué no arrancó.
fn log_tail(path: &Path) -> String {
    let text = std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
}

impl ManagedEngine {
    /// Arranca el motor y espera a que el modelo esté cargado.
    pub async fn start(cfg: &EngineConfig) -> Result<Self, EngineError> {
        if !cfg.server.is_file() {
            return Err(EngineError::NoServer);
        }
        if !cfg.model.is_file() {
            return Err(EngineError::NoModel);
        }
        if let Some(dir) = cfg.log.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let log = std::fs::File::create(&cfg.log)?;
        let port = free_port()?;
        let mut cmd = Command::new(&cfg.server);
        cmd.args(cfg.args(port))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .kill_on_drop(true);
        // Las bibliotecas del motor (ggml, llama) están junto al ejecutable.
        if let Some(dir) = cfg.server.parent() {
            cmd.current_dir(dir);
            #[cfg(target_os = "linux")]
            {
                let mut paths = vec![dir.to_path_buf()];
                if let Some(old) = std::env::var_os("LD_LIBRARY_PATH") {
                    paths.extend(std::env::split_paths(&old));
                }
                if let Ok(joined) = std::env::join_paths(paths) {
                    cmd.env("LD_LIBRARY_PATH", joined);
                }
            }
        }
        #[cfg(windows)]
        {
            // Sin ventana de consola.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(EngineError::Spawn)?;
        // Si TermX muere sin poder cerrar el motor, el siguiente arranque lo encuentra aquí.
        if let Some(pid) = child.id() {
            let _ = std::fs::write(
                pid_file(&cfg.log),
                format!("{pid}\n{}", cfg.server.display()),
            );
        }
        let base_url = format!("http://127.0.0.1:{port}");
        let health = format!("{base_url}/health");
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()?;
        let deadline = Instant::now() + cfg.start_timeout;
        loop {
            if let Some(status) = child.try_wait()? {
                let _ = std::fs::remove_file(pid_file(&cfg.log));
                return Err(EngineError::Exited {
                    code: status.code(),
                    log: log_tail(&cfg.log),
                });
            }
            // 503 mientras carga el modelo, 200 cuando está listo.
            if let Ok(r) = http.get(&health).send().await
                && r.status().is_success()
            {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                let _ = std::fs::remove_file(pid_file(&cfg.log));
                return Err(EngineError::Timeout {
                    log: log_tail(&cfg.log),
                });
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        tracing::info!(%base_url, model = %cfg.model.display(), "motor de IA integrado listo");
        Ok(Self {
            child,
            base_url,
            alias: cfg.alias(),
            pid_file: pid_file(&cfg.log),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn alias(&self) -> &str {
        &self.alias
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Detiene el proceso y espera a que salga.
    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
        let _ = std::fs::remove_file(&self.pid_file);
    }
}

/// Archivo con el PID del motor en marcha, junto a su registro.
pub fn pid_file(log: &Path) -> PathBuf {
    log.with_extension("pid")
}

/// Cierra un motor que quedó huérfano (TermX se cerró a la fuerza o se colgó). Solo mata
/// el proceso si sigue siendo el mismo ejecutable que TermX arrancó.
pub fn reap_stale(log: &Path) {
    let path = pid_file(log);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let mut lines = text.lines();
    let (Some(pid), Some(server)) = (
        lines.next().and_then(|p| p.trim().parse::<u32>().ok()),
        lines.next(),
    ) else {
        return;
    };
    let Some(exe) = Path::new(server)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
    else {
        return;
    };
    if pid == std::process::id() {
        return;
    }
    #[cfg(unix)]
    let (probe, kill) = (
        std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .output(),
        ["kill", "-9"],
    );
    #[cfg(windows)]
    let (probe, kill) = (
        {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
                .creation_flags(0x0800_0000)
                .output()
        },
        ["taskkill", "/F"],
    );
    let alive = probe
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(&exe))
        .unwrap_or(false);
    if alive {
        tracing::warn!(pid, "cerrando el motor de IA que quedó huérfano");
        let mut cmd = std::process::Command::new(kill[0]);
        cmd.arg(kill[1]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.arg("/PID").creation_flags(0x0800_0000);
        }
        let _ = cmd.arg(pid.to_string()).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_port_never_repeats_a_recent_one() {
        // Con ~28 000 puertos al azar, 1 000 peticiones repiten casi seguro si no se recuerdan.
        let ports: std::collections::HashSet<u16> =
            (0..1_000).map(|_| free_port().unwrap()).collect();
        assert_eq!(ports.len(), 1_000);
    }
}
