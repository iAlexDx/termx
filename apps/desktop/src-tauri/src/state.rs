use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use termx_profiles::ProfileStore;
use termx_session::SessionHandle;
use termx_ssh::known_hosts::{HostKeyDecision, KnownHosts};
use termx_vault::Vault;
use tokio::sync::oneshot;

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
}

/// Estado global de la app. Cada lock se toma solo lo que dura una operación corta:
/// ninguna sesión espera por otra ni por la bóveda.
pub struct AppState {
    pub paths: Paths,
    next_id: AtomicU32,
    sessions: RwLock<HashMap<SessionId, Arc<SessionHandle>>>,
    /// `None` = bloqueada (la clave no está en memoria).
    pub vault: Mutex<Option<Vault>>,
    pub profiles: Mutex<ProfileStore>,
    pub profiles_save: tokio::sync::Mutex<()>,
    pub known_hosts: Arc<KnownHosts>,
    pub host_key_prompts: HostKeyPrompts,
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
        Self {
            known_hosts: Arc::new(KnownHosts::new(paths.known_hosts())),
            paths,
            next_id: AtomicU32::new(0),
            sessions: RwLock::default(),
            vault: Mutex::new(None),
            profiles: Mutex::new(profiles),
            profiles_save: tokio::sync::Mutex::new(()),
            host_key_prompts: HostKeyPrompts::default(),
        }
    }

    pub fn insert(&self, session: SessionHandle) -> SessionId {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.sessions
            .write()
            .expect("lock de sesiones envenenado")
            .insert(id, Arc::new(session));
        id
    }

    /// El lock se suelta antes de devolver: ninguna sesión espera por otra.
    pub fn get(&self, id: SessionId) -> Option<Arc<SessionHandle>> {
        self.sessions.read().ok()?.get(&id).cloned()
    }

    pub fn remove(&self, id: SessionId) -> Option<Arc<SessionHandle>> {
        self.sessions.write().ok()?.remove(&id)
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
