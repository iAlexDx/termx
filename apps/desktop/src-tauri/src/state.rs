use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use termx_session::SessionHandle;

pub type SessionId = u32;

/// Estado global de la app. En la Fase 1 se suman bóveda, ajustes y licencia.
#[derive(Default)]
pub struct AppState {
    next_id: AtomicU32,
    sessions: RwLock<HashMap<SessionId, Arc<SessionHandle>>>,
}

impl AppState {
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
