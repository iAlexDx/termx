use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use termx_fingerprint::ManualHint;
use termx_highlight::{HighlightConfig, RuleSet};
use termx_history::HistoryStore;
use termx_license::{Feature, Gate, Verifier};
use termx_profiles::ProfileStore;
use termx_profiles::snippets::SnippetStore;
use termx_scripting::ScriptRun;
use termx_session::{LogConfig, SessionHandle};
use termx_sftp::SftpClient;
use termx_ssh::forward::{Forward, ForwardSpec};
use termx_ssh::known_hosts::{HostKeyDecision, KnownHosts};
use termx_vault::Vault;

use crate::commands::error::CmdError;
use tokio::sync::{oneshot, watch};

pub type SessionId = u32;

/// Archivos de la app. Por defecto, el directorio de datos del SO
/// (`%APPDATA%\com.termx.desktop`, `~/Library/Application Support/…`, `~/.local/share/…`).
/// `TERMX_DATA_DIR` lo cambia (modo portable, pruebas).
#[derive(Debug, Clone)]
pub struct Paths {
    pub dir: PathBuf,
}

impl Paths {
    pub fn vault(&self) -> PathBuf {
        self.dir.join("vault.json")
    }
    pub fn profiles(&self) -> PathBuf {
        self.dir.join("profiles.json")
    }
    pub fn known_hosts(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }
    pub fn logs(&self) -> PathBuf {
        self.dir.join("logs")
    }
    /// Ajuste global de los logs de sesión.
    pub fn logging(&self) -> PathBuf {
        self.dir.join("logging.json")
    }
    pub fn snippets(&self) -> PathBuf {
        self.dir.join("snippets.json")
    }
    pub fn highlight(&self) -> PathBuf {
        self.dir.join("highlight.json")
    }
    /// Comandos del autocompletado.
    pub fn history(&self) -> PathBuf {
        self.dir.join("history.json")
    }
    pub fn license(&self) -> PathBuf {
        self.dir.join("license.key")
    }
    pub fn scripts(&self) -> PathBuf {
        self.dir.join("scripts")
    }
    pub fn updates(&self) -> PathBuf {
        self.dir.join("updates.json")
    }
    #[cfg(feature = "ai")]
    pub fn ai(&self) -> PathBuf {
        self.dir.join("ai.json")
    }
    /// Modelos GGUF del motor de IA integrado.
    #[cfg(feature = "ai")]
    pub fn ai_models(&self) -> PathBuf {
        self.dir.join("ai-models")
    }
}

/// Túnel abierto en una sesión.
pub struct LiveTunnel {
    pub id: u32,
    /// `true` si vino del perfil (se vuelve a abrir al reconectar).
    pub from_profile: bool,
    pub forward: Forward,
}

/// Sesión abierta y lo que cuelga de su conexión SSH: túneles y cliente SFTP.
pub struct LiveSession {
    pub handle: SessionHandle,
    pub tunnels: Mutex<Vec<LiveTunnel>>,
    next_tunnel: AtomicU32,
    /// Se abre la primera vez que el panel SFTP lo pide.
    pub sftp: tokio::sync::Mutex<Option<Arc<SftpClient>>>,
    /// Fabricante del perfil (capa 4), para volver a él al quitar el fabricante forzado.
    pub profile_hint: Option<ManualHint>,
    /// Para encender el log con la sesión abierta (`None` en la terminal local).
    pub log_recipe: Option<crate::commands::session::LogRecipe>,
}

impl LiveSession {
    pub fn new(handle: SessionHandle, profile_hint: Option<ManualHint>) -> Self {
        Self {
            profile_hint,
            handle,
            tunnels: Mutex::default(),
            next_tunnel: AtomicU32::new(0),
            sftp: tokio::sync::Mutex::new(None),
            log_recipe: None,
        }
    }

    pub fn add_tunnel(&self, forward: Forward, from_profile: bool) -> u32 {
        let id = self.next_tunnel.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut t) = self.tunnels.lock() {
            t.push(LiveTunnel {
                id,
                from_profile,
                forward,
            });
        }
        id
    }

    pub fn take_tunnel(&self, id: u32) -> Option<Forward> {
        let mut t = self.tunnels.lock().ok()?;
        let i = t.iter().position(|x| x.id == id)?;
        Some(t.remove(i).forward)
    }

    pub fn tunnel_count(&self) -> usize {
        self.tunnels.lock().map_or(0, |t| t.len())
    }

    pub fn has_tunnel(&self, spec: &ForwardSpec) -> bool {
        self.tunnels
            .lock()
            .is_ok_and(|t| t.iter().any(|x| &x.forward.spec == spec))
    }
}

impl std::ops::Deref for LiveSession {
    type Target = SessionHandle;
    fn deref(&self) -> &SessionHandle {
        &self.handle
    }
}

/// Estado global de la app. Cada lock se toma solo lo que dura una operación corta:
/// ninguna sesión espera por otra ni por la bóveda.
pub struct AppState {
    pub paths: Paths,
    next_id: AtomicU32,
    sessions: RwLock<HashMap<SessionId, Arc<LiveSession>>>,
    /// `None` = bloqueada (la clave no está en memoria).
    pub vault: Mutex<Option<Vault>>,
    pub profiles: Mutex<ProfileStore>,
    pub profiles_save: tokio::sync::Mutex<()>,
    pub known_hosts: Arc<KnownHosts>,
    pub host_key_prompts: HostKeyPrompts,
    pub snippets: Mutex<SnippetStore>,
    pub snippets_save: tokio::sync::Mutex<()>,
    /// Configuración del resaltado y reglas compiladas que leen todas las sesiones.
    pub highlight: Mutex<HighlightConfig>,
    pub highlight_save: tokio::sync::Mutex<()>,
    pub highlight_rules: watch::Sender<Arc<RuleSet>>,
    /// Historial del autocompletado.
    pub history: Mutex<HistoryStore>,
    pub history_save: tokio::sync::Mutex<()>,
    /// Ajuste global de logs; carpetas y sesiones lo cambian campo a campo.
    pub logging: RwLock<LogConfig>,
    /// IA local opcional. Apagada = un `RwLock` con `Disabled` y nada más.
    #[cfg(feature = "ai")]
    pub ai: crate::commands::ai::AiState,
    /// Licencia y lo que permite ahora (cambia al activar o quitar).
    pub license: RwLock<LicenseState>,
    /// Scripts en ejecución.
    scripts: ScriptRuns,
    /// Ajustes del actualizador.
    pub updates: Mutex<crate::commands::updates::UpdateSettings>,
    /// Transferencias SFTP en curso: id → bandera de cancelación.
    pub transfers: Mutex<HashMap<u32, Arc<AtomicBool>>>,
    next_transfer: AtomicU32,
}

impl AppState {
    pub fn new(dir: &Path) -> Self {
        let paths = Paths {
            dir: dir.to_path_buf(),
        };
        let profiles = ProfileStore::load(&paths.profiles()).unwrap_or_else(|e| {
            // Un archivo dañado no se sobrescribe: se aparta y se empieza vacío.
            let backup = paths.profiles().with_extension("dañado.json");
            tracing::error!(error = %e, backup = %backup.display(), "perfiles ilegibles");
            let _ = std::fs::rename(paths.profiles(), backup);
            ProfileStore::default()
        });
        let snippets = SnippetStore::load(&paths.snippets()).unwrap_or_else(|e| {
            let backup = paths.snippets().with_extension("dañado.json");
            tracing::error!(error = %e, backup = %backup.display(), "snippets ilegibles");
            let _ = std::fs::rename(paths.snippets(), backup);
            SnippetStore::default()
        });
        let highlight = HighlightConfig::load(&paths.highlight()).unwrap_or_else(|e| {
            let backup = paths.highlight().with_extension("dañado.json");
            tracing::error!(error = %e, backup = %backup.display(), "resaltado ilegible");
            let _ = std::fs::rename(paths.highlight(), backup);
            HighlightConfig::default()
        });
        let history = HistoryStore::load(&paths.history()).unwrap_or_else(|e| {
            let backup = paths.history().with_extension("dañado.json");
            tracing::error!(error = %e, backup = %backup.display(), "historial ilegible");
            let _ = std::fs::rename(paths.history(), backup);
            HistoryStore::default()
        });
        let (highlight_rules, _) = watch::channel(Arc::new(highlight.rule_set()));
        let logging = LogConfig::load(&paths.logging());
        let license = LicenseState::load(&paths.license());
        let updates = crate::commands::updates::UpdateSettings::load(&paths.updates());
        Self {
            license: RwLock::new(license),
            scripts: ScriptRuns::default(),
            updates: Mutex::new(updates),
            #[cfg(feature = "ai")]
            ai: crate::commands::ai::AiState::load(&paths.ai(), paths.ai_models()),
            highlight: Mutex::new(highlight),
            history: Mutex::new(history),
            history_save: tokio::sync::Mutex::new(()),
            logging: RwLock::new(logging),
            highlight_save: tokio::sync::Mutex::new(()),
            highlight_rules,
            known_hosts: Arc::new(KnownHosts::new(paths.known_hosts())),
            snippets: Mutex::new(snippets),
            snippets_save: tokio::sync::Mutex::new(()),
            transfers: Mutex::default(),
            next_transfer: AtomicU32::new(0),
            paths,
            next_id: AtomicU32::new(0),
            sessions: RwLock::default(),
            vault: Mutex::new(None),
            profiles: Mutex::new(profiles),
            profiles_save: tokio::sync::Mutex::new(()),
            host_key_prompts: HostKeyPrompts::default(),
        }
    }

    pub fn insert(&self, session: Arc<LiveSession>) -> SessionId {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.sessions
            .write()
            .expect("lock de sesiones envenenado")
            .insert(id, session);
        id
    }

    /// El lock se suelta antes de devolver: ninguna sesión espera por otra.
    pub fn get(&self, id: SessionId) -> Option<Arc<LiveSession>> {
        self.sessions.read().ok()?.get(&id).cloned()
    }

    /// Sesiones abiertas con estos ids (las que ya no existen se omiten).
    pub fn get_many(&self, ids: &[SessionId]) -> Vec<(SessionId, Arc<LiveSession>)> {
        let Ok(map) = self.sessions.read() else {
            return Vec::new();
        };
        ids.iter()
            .filter_map(|id| map.get(id).map(|s| (*id, s.clone())))
            .collect()
    }

    pub fn remove(&self, id: SessionId) -> Option<Arc<LiveSession>> {
        self.sessions.write().ok()?.remove(&id)
    }

    /// Registra una transferencia y devuelve su id y su bandera de cancelación.
    pub fn new_transfer(&self) -> (u32, Arc<AtomicBool>) {
        let id = self.next_transfer.fetch_add(1, Ordering::Relaxed) + 1;
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut t) = self.transfers.lock() {
            t.insert(id, flag.clone());
        }
        (id, flag)
    }

    /// Topes de uso según la licencia y la edición (Lite portable o instalable).
    pub fn limits(&self) -> termx_license::Limits {
        let lite = crate::edition::Edition::current() == crate::edition::Edition::Lite;
        self.license.read().map_or(
            termx_license::Limits::for_tier(termx_license::Tier::Free, lite),
            |l| l.gate.limits(lite),
        )
    }

    /// Túneles abiertos ahora, sumando todas las sesiones.
    pub fn open_tunnels(&self) -> usize {
        self.sessions
            .read()
            .map_or(0, |s| s.values().map(|l| l.tunnel_count()).sum())
    }

    /// Error `limitTunnels` si abrir `more` túneles más pasa del tope.
    pub fn check_tunnels(&self, more: usize) -> Result<(), CmdError> {
        match self.limits().tunnels {
            Some(max) if self.open_tunnels() + more > max as usize => {
                Err(CmdError::limit("limitTunnels", max))
            }
            _ => Ok(()),
        }
    }

    /// Error `aiNotInPlan` si la IA no está en este plan (Lite portable sin licencia).
    #[cfg(feature = "ai")]
    pub fn require_ai(&self, feature: Feature) -> Result<(), CmdError> {
        if !self.limits().ai {
            return Err(CmdError::new(
                "aiNotInPlan",
                "TermX Lite sin licencia no incluye la IA",
            ));
        }
        self.require(feature)
    }

    /// Error `needsLicense` si el nivel actual no incluye `feature`.
    pub fn require(&self, feature: Feature) -> Result<(), CmdError> {
        let allowed = self.license.read().is_ok_and(|l| l.gate.allows(feature));
        if allowed {
            Ok(())
        } else {
            Err(CmdError::new(
                "needsLicense",
                format!(
                    "{feature:?} necesita una licencia {}",
                    feature.min_tier().as_str()
                ),
            ))
        }
    }

    pub fn add_script_run(&self, run: ScriptRun) -> u32 {
        self.scripts.add(run)
    }

    pub fn cancel_script_run(&self, id: u32) {
        self.scripts.cancel(id);
    }

    pub fn scripts_handle(&self) -> ScriptRuns {
        self.scripts.clone()
    }

    pub fn end_transfer(&self, id: u32) {
        if let Ok(mut t) = self.transfers.lock() {
            t.remove(&id);
        }
    }
}

/// Licencia instalada y verificador con las llaves públicas de esta compilación.
pub struct LicenseState {
    pub verifier: Verifier,
    pub gate: Gate,
    /// La licencia guardada no verificó: se muestra en Ajustes y la app sigue en Free.
    pub load_error: Option<String>,
}

impl LicenseState {
    fn load(path: &Path) -> Self {
        let verifier = Verifier::embedded();
        let (license, load_error) = match termx_license::load(path, &verifier) {
            Ok(l) => (l, None),
            Err(e) => {
                tracing::error!(error = %e, "licencia guardada inválida: se sigue en Free");
                (None, Some(e.to_string()))
            }
        };
        let gate = Gate::new(license, termx_license::now(), termx_license::build_date());
        Self {
            verifier,
            gate,
            load_error,
        }
    }
}

/// Scripts en ejecución: id → ejecución (para cancelarla).
#[derive(Default, Clone)]
pub struct ScriptRuns {
    next: Arc<AtomicU32>,
    runs: Arc<Mutex<HashMap<u32, ScriptRun>>>,
}

impl ScriptRuns {
    fn add(&self, run: ScriptRun) -> u32 {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        if let Ok(mut r) = self.runs.lock() {
            r.retain(|_, run| !run.is_finished());
            r.insert(id, run);
        }
        id
    }

    fn cancel(&self, id: u32) {
        if let Ok(r) = self.runs.lock()
            && let Some(run) = r.get(&id)
        {
            run.cancel();
        }
    }

    pub fn remove(&self, id: u32) {
        if let Ok(mut r) = self.runs.lock() {
            r.remove(&id);
        }
    }
}

/// Preguntas de llave de host esperando respuesta del usuario.
#[derive(Default, Clone)]
pub struct HostKeyPrompts {
    next: Arc<AtomicU32>,
    pending: Arc<Mutex<HashMap<u32, oneshot::Sender<HostKeyDecision>>>>,
}

impl HostKeyPrompts {
    pub fn register(&self) -> (u32, oneshot::Receiver<HostKeyDecision>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .expect("lock de preguntas envenenado")
            .insert(id, tx);
        (id, rx)
    }

    pub fn answer(&self, id: u32, decision: HostKeyDecision) -> bool {
        let tx = self.pending.lock().ok().and_then(|mut p| p.remove(&id));
        tx.is_some_and(|tx| tx.send(decision).is_ok())
    }

    pub fn discard(&self, id: u32) {
        if let Ok(mut p) = self.pending.lock() {
            p.remove(&id);
        }
    }
}
