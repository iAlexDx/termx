//! # termx-profiles
//!
//! Perfiles de sesión guardados, organizados en un árbol de carpetas.
//!
//! **Herencia:** cada carpeta y cada sesión tiene [`Settings`] donde todo es opcional.
//! Al conectar, [`ProfileStore::resolve`] recorre el camino raíz → sesión y el valor
//! más cercano gana. Ejemplo: la carpeta `Clientes/ACME` fija usuario `netops` y la
//! credencial de la bóveda; sus 40 routers solo definen el host.
//!
//! El crate es puro (sin E/S salvo `load`/`save`) y no sabe nada de SSH ni de la UI:
//! las credenciales se referencian por id de la bóveda, nunca en claro.
//!
//! **Bastiones:** `jump` apunta a otra sesión guardada; esa sesión puede tener su
//! propio `jump`, y así se forma la cadena (ProxyJump encadenado). Se hereda como
//! cualquier otro campo: una carpeta puede decir "todo lo de aquí dentro, por el
//! bastión X". [`ProfileStore::resolve_jumps`] devuelve la cadena en orden.
//!
//! También guarda los snippets de la barra inferior: ver [`snippets`].

pub mod snippets;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use termx_fingerprint::ManualHint;

pub type NodeId = String;

const VERSION: u32 = 1;

/// Saltos máximos en una cadena de bastiones.
pub const MAX_JUMPS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("nodo no encontrado: {0}")]
    NotFound(NodeId),
    #[error("el destino debe ser una carpeta")]
    ParentNotFolder,
    #[error("no se puede mover una carpeta dentro de sí misma")]
    Cycle,
    #[error("el nombre no puede estar vacío")]
    EmptyName,
    #[error("la sesión no tiene host (ni propio ni heredado)")]
    MissingHost,
    #[error("la sesión serie no tiene puerto (ni propio ni heredado)")]
    MissingSerialPort,
    #[error("el bastión «{0}» ya no existe")]
    JumpMissing(NodeId),
    #[error("la cadena de bastiones forma un ciclo en «{0}»")]
    JumpCycle(String),
    #[error("el bastión «{0}» debe ser una sesión SSH")]
    JumpNotSsh(String),
    #[error("demasiados bastiones encadenados (máximo {MAX_JUMPS})")]
    JumpTooDeep,
    #[error("al proxy le falta el host o el puerto")]
    InvalidProxy,
    #[error("túnel inválido: {0}")]
    InvalidTunnel(String),
    #[error("archivo de perfiles ilegible: {0}")]
    Corrupt(String),
    #[error("versión de perfiles no soportada: {0}")]
    Unsupported(u32),
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ProfileError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    Folder,
    Session,
}

/// Cómo se autentica la sesión. Las contraseñas y llaves viven en la bóveda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AuthSetting {
    /// Preguntar la contraseña al conectar (no se guarda).
    #[serde(rename_all = "camelCase")]
    Prompt,
    /// Credencial de la bóveda (contraseña o llave privada).
    #[serde(rename_all = "camelCase")]
    Vault { credential_id: String },
    /// Llave en disco (`~/.ssh/id_ed25519`); su passphrase, opcional, en la bóveda.
    #[serde(rename_all = "camelCase")]
    KeyFile {
        path: String,
        passphrase_credential_id: Option<String>,
        /// Certificado OpenSSH. `None` = `<path>-cert.pub`, si existe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        certificate_path: Option<String>,
    },
    /// Agente SSH del sistema (ssh-agent, Pageant, 1Password…).
    #[serde(rename_all = "camelCase")]
    Agent {
        /// Socket o tubería de otro agente. `None` = el del sistema.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        socket: Option<String>,
        /// Huella de la única llave a usar. `None` = probarlas todas.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fingerprint: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProxyKind {
    /// Sin proxy (corta la herencia de la carpeta).
    None,
    Http,
    Socks5,
}

/// Proxy por el que sale la conexión. El usuario y la contraseña, si los pide, son una
/// credencial de la bóveda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySetting {
    pub kind: ProxyKind,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_id: Option<String>,
}

impl ProxySetting {
    fn validate(&self) -> Result<()> {
        if self.kind != ProxyKind::None
            && (self.host.trim().is_empty()
                || self.host.trim().contains(char::is_whitespace)
                || self.port == 0)
        {
            return Err(ProfileError::InvalidProxy);
        }
        Ok(())
    }
}

/// Protocolo de la sesión.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    #[default]
    Ssh,
    Telnet,
    Serial,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            Self::Ssh => 22,
            Self::Telnet => 23,
            Self::Serial => 0,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Telnet => "telnet",
            Self::Serial => "serial",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TunnelKind {
    /// `-L`: escucha aquí, sale desde el servidor.
    Local,
    /// `-R`: escucha el servidor, sale desde aquí.
    Remote,
    /// `-D`: proxy SOCKS5 local.
    Dynamic,
}

/// Túnel guardado en un perfil; se abre al conectar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelSpec {
    pub kind: TunnelKind,
    /// Vacío = `127.0.0.1` (solo este equipo).
    #[serde(default)]
    pub bind_addr: String,
    pub bind_port: u16,
    #[serde(default)]
    pub dest_host: String,
    #[serde(default)]
    pub dest_port: u16,
}

impl TunnelSpec {
    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(ProfileError::InvalidTunnel(m.into()));
        if self.kind != TunnelKind::Remote && self.bind_port == 0 {
            return bad("falta el puerto de escucha");
        }
        if self.kind != TunnelKind::Dynamic {
            if self.dest_host.trim().is_empty() {
                return bad("falta el host de destino");
            }
            if self.dest_port == 0 {
                return bad("falta el puerto de destino");
            }
        }
        if self.bind_addr.contains(char::is_whitespace)
            || self.dest_host.contains(char::is_whitespace)
        {
            return bad("las direcciones no llevan espacios");
        }
        Ok(())
    }
}

/// Puerto serie. Mismos nombres JSON que `termx-serial` para pasarlo tal cual.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SerialSettings {
    pub port: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    /// `none` | `odd` | `even`
    pub parity: String,
    pub stop_bits: u8,
    /// `none` | `software` | `hardware`
    pub flow_control: String,
}

impl Default for SerialSettings {
    fn default() -> Self {
        Self {
            port: String::new(),
            baud_rate: 9600,
            data_bits: 8,
            parity: "none".into(),
            stop_bits: 1,
            flow_control: "none".into(),
        }
    }
}

/// Propiedades heredables. `None` = heredar de la carpeta padre.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthSetting>,
    /// KEX y cifrados antiguos para equipos legacy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_algorithms: Option<bool>,
    /// Fabricante / OS fijado a mano (Capa 4 del fingerprinting).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<ManualHint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keepalive_secs: Option<u32>,
    /// Guardar la salida de la sesión en un archivo con marcas de tiempo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logging: Option<bool>,
    /// Carpeta de logs; si no hay, la de la app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_dir: Option<String>,
    /// Plantilla del nombre del log (`%n_%Y%m%d-%t.log`, ver `termx_session::logname`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_file_name: Option<String>,
    /// Regex buscar → reemplazar sobre el nombre generado. Patrón vacío = sin regex
    /// (corta la herencia).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_name_rewrite: Option<NameRewrite>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_timestamps: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_timestamp_format: Option<String>,
    /// Guardar los códigos de terminal tal cual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_raw: Option<bool>,
    /// Líneas propias de TermX (conectado, cerrada).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_notes: Option<bool>,
    /// `lf` | `crlf`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_line_ending: Option<String>,
    /// `unique` | `append` | `overwrite`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_on_exists: Option<String>,
    /// 0 = sin límite.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_max_size_mb: Option<u32>,
    /// Reconectar solo si la conexión se pierde (no tras un `exit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_reconnect: Option<bool>,
    /// Color de la pestaña (`#rrggbb`), útil para marcar producción.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Sesión guardada que hace de bastión. `Some("")` = conexión directa (corta la
    /// herencia de una carpeta que sí usa bastión).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump: Option<NodeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxySetting>,
    /// Túneles que se abren al conectar. `Some(vec![])` = ninguno (corta la herencia).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tunnels: Option<Vec<TunnelSpec>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<SerialSettings>,
}

/// Regex que reescribe el nombre del log (`$1`, `${grupo}` en el reemplazo).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NameRewrite {
    pub pattern: String,
    pub replace: String,
}

/// Ajustes de log que la sesión fija o hereda de sus carpetas. `None` = el ajuste
/// global de la app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogOverrides {
    pub file_name: Option<String>,
    pub name_rewrite: Option<NameRewrite>,
    pub timestamps: Option<bool>,
    pub timestamp_format: Option<String>,
    pub raw: Option<bool>,
    pub notes: Option<bool>,
    pub line_ending: Option<String>,
    pub on_exists: Option<String>,
    pub max_size_mb: Option<u32>,
}

/// Una carpeta o una sesión del árbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub name: String,
    pub kind: NodeKind,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub notes: String,
}

/// De dónde sale un valor resuelto, para que la UI diga "heredado de ACME".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "camelCase")]
pub enum Source {
    Default,
    #[serde(rename_all = "camelCase")]
    Own,
    #[serde(rename_all = "camelCase")]
    Inherited {
        node_id: NodeId,
        name: String,
    },
}

/// Configuración efectiva de una sesión tras aplicar la herencia.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    pub id: NodeId,
    pub name: String,
    /// Carpetas desde la raíz, sin la propia sesión.
    pub path: Vec<String>,
    pub protocol: Protocol,
    /// Vacío en sesiones serie.
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub auth: AuthSetting,
    pub legacy_algorithms: bool,
    pub device: Option<ManualHint>,
    pub term: String,
    pub keepalive_secs: u32,
    /// `None` = lo que diga el ajuste global de logs.
    pub logging: Option<bool>,
    pub log_dir: Option<String>,
    pub log: LogOverrides,
    pub auto_reconnect: bool,
    pub color: Option<String>,
    /// Bastión directo (el siguiente salto hacia atrás); la cadena completa la da
    /// [`ProfileStore::resolve_jumps`].
    pub jump: Option<NodeId>,
    /// `None` = conexión directa.
    pub proxy: Option<ProxySetting>,
    pub tunnels: Vec<TunnelSpec>,
    pub serial: Option<SerialSettings>,
    /// Origen de cada campo (`host`, `port`, `username`…).
    pub sources: BTreeMap<String, Source>,
}

/// Resultado de búsqueda para la paleta Ctrl+K.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub id: NodeId,
    pub name: String,
    pub path: Vec<String>,
    pub host: Option<String>,
    pub score: i32,
}

/// Una sesión de una importación en lote ([`ProfileStore::import`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportItem {
    pub name: String,
    /// Carpetas bajo la base; las que faltan se crean.
    pub folder: Vec<String>,
    /// `settings.jump` puede ser ya el id de una sesión guardada.
    pub settings: Settings,
    pub notes: String,
    /// Bastión que va en la misma importación (posición en la lista).
    pub jump_item: Option<usize>,
    /// Actualizar esta sesión en vez de crear otra.
    pub update_id: Option<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileStore {
    version: u32,
    /// El orden del vector es el orden entre hermanos.
    nodes: Vec<Node>,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self {
            version: VERSION,
            nodes: Vec::new(),
        }
    }
}

impl ProfileStore {
    /// Carga el archivo; si no existe, árbol vacío.
    pub fn load(path: &Path) -> Result<Self> {
        let raw = match std::fs::read(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let store: Self =
            serde_json::from_slice(&raw).map_err(|e| ProfileError::Corrupt(e.to_string()))?;
        if store.version != VERSION {
            return Err(ProfileError::Unsupported(store.version));
        }
        Ok(store)
    }

    /// Escritura atómica (temporal + rename).
    pub fn save(&self, path: &Path) -> Result<()> {
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| ProfileError::Corrupt(e.to_string()))?;
        write_atomic(path, &json)
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn get(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| ProfileError::NotFound(id.into()))
    }

    pub fn children<'a>(&'a self, parent: Option<&'a str>) -> impl Iterator<Item = &'a Node> {
        self.nodes
            .iter()
            .filter(move |n| n.parent.as_deref() == parent)
    }

    fn check_parent(&self, parent: Option<&str>) -> Result<()> {
        match parent {
            None => Ok(()),
            Some(p) => match self.get(p) {
                Some(n) if n.kind == NodeKind::Folder => Ok(()),
                Some(_) => Err(ProfileError::ParentNotFolder),
                None => Err(ProfileError::NotFound(p.into())),
            },
        }
    }

    /// Crea una carpeta o sesión al final de `parent`. Devuelve su id.
    pub fn add(
        &mut self,
        parent: Option<&str>,
        kind: NodeKind,
        name: &str,
        settings: Settings,
    ) -> Result<NodeId> {
        let name = clean_name(name)?;
        validate(&settings)?;
        self.check_parent(parent)?;
        let id = self.new_id();
        self.nodes.push(Node {
            id: id.clone(),
            parent: parent.map(str::to_string),
            name,
            kind,
            settings,
            notes: String::new(),
        });
        Ok(id)
    }

    /// Crea o actualiza muchas sesiones bajo `base`, todas o ninguna. Devuelve cuántas
    /// creó y cuántas actualizó (sin contar carpetas).
    pub fn import(&mut self, base: Option<&str>, items: Vec<ImportItem>) -> Result<(usize, usize)> {
        let mut next = self.clone();
        let mut ids: Vec<NodeId> = Vec::with_capacity(items.len());
        let (mut created, mut updated) = (0, 0);
        for item in &items {
            let settings = item.settings.clone();
            let id = if let Some(id) = &item.update_id {
                next.update(id, &item.name, settings, item.notes.clone())?;
                updated += 1;
                id.clone()
            } else {
                let parent = next.ensure_path(base, &item.folder)?;
                let id = next.add(parent.as_deref(), NodeKind::Session, &item.name, settings)?;
                let i = next.index(&id)?;
                next.nodes[i].notes = item.notes.clone();
                created += 1;
                id
            };
            ids.push(id);
        }
        // Los saltos, al final: el bastión puede venir después en la lista.
        for (item, id) in items.iter().zip(&ids) {
            if let Some(j) = item.jump_item {
                let jump = ids
                    .get(j)
                    .ok_or_else(|| ProfileError::JumpMissing(j.to_string()))?;
                let i = next.index(id)?;
                next.nodes[i].settings.jump = Some(jump.clone());
            }
        }
        *self = next;
        Ok((created, updated))
    }

    /// Carpeta `path` bajo `base` (sin distinguir mayúsculas), creando lo que falte.
    fn ensure_path(&mut self, base: Option<&str>, path: &[String]) -> Result<Option<NodeId>> {
        let mut parent = base.map(str::to_string);
        for name in path {
            let wanted = name.trim().to_lowercase();
            let hit = self
                .children(parent.as_deref())
                .find(|n| n.kind == NodeKind::Folder && n.name.to_lowercase() == wanted)
                .map(|n| n.id.clone());
            parent = Some(match hit {
                Some(id) => id,
                None => self.add(
                    parent.as_deref(),
                    NodeKind::Folder,
                    name,
                    Settings::default(),
                )?,
            });
        }
        Ok(parent)
    }

    /// Cambia nombre, propiedades y notas.
    pub fn update(
        &mut self,
        id: &str,
        name: &str,
        settings: Settings,
        notes: String,
    ) -> Result<()> {
        let name = clean_name(name)?;
        validate(&settings)?;
        let i = self.index(id)?;
        let node = &mut self.nodes[i];
        node.name = name;
        node.settings = settings;
        node.notes = notes;
        Ok(())
    }

    /// Mueve un nodo a otra carpeta (o a la raíz), en la posición `index` entre sus nuevos
    /// hermanos (`None` = al final).
    pub fn move_node(
        &mut self,
        id: &str,
        new_parent: Option<&str>,
        index: Option<usize>,
    ) -> Result<()> {
        self.check_parent(new_parent)?;
        let i = self.index(id)?;
        if let Some(p) = new_parent
            && (p == id || self.ancestors(p).any(|a| a.id == id))
        {
            return Err(ProfileError::Cycle);
        }
        let mut node = self.nodes.remove(i);
        node.parent = new_parent.map(str::to_string);
        // Posición en el vector global que corresponde al hueco `index` entre hermanos.
        let sibling_positions: Vec<usize> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent.as_deref() == new_parent)
            .map(|(pos, _)| pos)
            .collect();
        let at = match index {
            Some(k) if k < sibling_positions.len() => sibling_positions[k],
            _ => sibling_positions.last().map_or(self.nodes.len(), |p| p + 1),
        };
        self.nodes.insert(at, node);
        Ok(())
    }

    /// Borra el nodo y, si es carpeta, todo su contenido. Devuelve cuántos nodos borró.
    pub fn remove(&mut self, id: &str) -> Result<usize> {
        self.index(id)?;
        let doomed: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|n| n.id == id || self.ancestors(&n.id).any(|a| a.id == id))
            .map(|n| n.id.clone())
            .collect();
        self.nodes.retain(|n| !doomed.contains(&n.id));
        Ok(doomed.len())
    }

    /// Copia una sesión (o carpeta con su contenido) justo después del original.
    pub fn duplicate(&mut self, id: &str) -> Result<NodeId> {
        let i = self.index(id)?;
        let original = self.nodes[i].clone();
        let new_root = self.new_id();
        let mut copies = vec![Node {
            id: new_root.clone(),
            name: format!("{} (copia)", original.name),
            ..original.clone()
        }];
        // Descendientes en orden, con ids nuevos y padres remapeados.
        let mut remap: HashMap<NodeId, NodeId> = HashMap::from([(original.id, new_root.clone())]);
        let descendants: Vec<Node> = self
            .nodes
            .iter()
            .filter(|n| self.ancestors(&n.id).any(|a| a.id == id))
            .cloned()
            .collect();
        for mut n in descendants {
            let fresh = self.new_id();
            remap.insert(n.id.clone(), fresh.clone());
            n.parent = n.parent.and_then(|p| remap.get(&p).cloned());
            n.id = fresh;
            copies.push(n);
        }
        let at = i + 1;
        self.nodes.splice(at..at, copies);
        Ok(new_root)
    }

    /// Ancestros del nodo, del padre hacia la raíz.
    pub fn ancestors<'a>(&'a self, id: &str) -> impl Iterator<Item = &'a Node> + 'a {
        let mut current = self.get(id).and_then(|n| n.parent.clone());
        let mut guard = self.nodes.len();
        std::iter::from_fn(move || {
            let pid = current.take()?;
            guard = guard.checked_sub(1)?; // protección ante archivos con ciclos
            let parent = self.get(&pid)?;
            current = parent.parent.clone();
            Some(parent)
        })
    }

    /// Aplica la herencia raíz → sesión. Falla si nadie define el host.
    pub fn resolve(&self, id: &str) -> Result<Resolved> {
        let node = self
            .get(id)
            .ok_or_else(|| ProfileError::NotFound(id.into()))?;
        let mut chain: Vec<&Node> = self.ancestors(id).collect();
        let path: Vec<String> = chain.iter().rev().map(|n| n.name.clone()).collect();
        chain.insert(0, node); // [sesión, padre, abuelo, …]

        let mut sources = BTreeMap::new();
        macro_rules! pick {
            ($field:ident) => {{
                let mut found = None;
                for n in &chain {
                    if let Some(v) = &n.settings.$field {
                        let src = if n.id == node.id {
                            Source::Own
                        } else {
                            Source::Inherited {
                                node_id: n.id.clone(),
                                name: n.name.clone(),
                            }
                        };
                        found = Some((v.clone(), src));
                        break;
                    }
                }
                let (value, src) = match found {
                    Some((v, s)) => (Some(v), s),
                    None => (None, Source::Default),
                };
                sources.insert(camel(stringify!($field)), src);
                value
            }};
        }

        let protocol = pick!(protocol).unwrap_or_default();
        let host = pick!(host).filter(|h| !h.trim().is_empty());
        let resolved = Resolved {
            id: node.id.clone(),
            name: node.name.clone(),
            path,
            protocol,
            host: String::new(),
            port: pick!(port).unwrap_or(protocol.default_port()),
            username: pick!(username).filter(|u| !u.is_empty()),
            auth: pick!(auth).unwrap_or(AuthSetting::Prompt),
            legacy_algorithms: pick!(legacy_algorithms).unwrap_or(false),
            device: pick!(device),
            term: pick!(term).unwrap_or_else(|| "xterm-256color".into()),
            keepalive_secs: pick!(keepalive_secs).unwrap_or(30),
            logging: pick!(logging),
            log_dir: pick!(log_dir).filter(|d| !d.is_empty()),
            log: LogOverrides {
                file_name: pick!(log_file_name).filter(|f| !f.trim().is_empty()),
                name_rewrite: pick!(log_name_rewrite),
                timestamps: pick!(log_timestamps),
                timestamp_format: pick!(log_timestamp_format).filter(|f| !f.is_empty()),
                raw: pick!(log_raw),
                notes: pick!(log_notes),
                line_ending: pick!(log_line_ending),
                on_exists: pick!(log_on_exists),
                max_size_mb: pick!(log_max_size_mb),
            },
            auto_reconnect: pick!(auto_reconnect).unwrap_or(false),
            color: pick!(color),
            jump: pick!(jump).filter(|j| !j.is_empty() && *j != node.id),
            proxy: pick!(proxy).filter(|p| p.kind != ProxyKind::None),
            tunnels: pick!(tunnels).unwrap_or_default(),
            serial: pick!(serial),
            sources,
        };
        if protocol == Protocol::Serial {
            if resolved
                .serial
                .as_ref()
                .is_none_or(|s| s.port.trim().is_empty())
            {
                return Err(ProfileError::MissingSerialPort);
            }
            return Ok(Resolved {
                host: host.unwrap_or_default(),
                jump: None,
                proxy: None,
                tunnels: Vec::new(),
                ..resolved
            });
        }
        let host = host.ok_or(ProfileError::MissingHost)?;
        Ok(Resolved { host, ..resolved })
    }

    /// Cadena de bastiones de una sesión, del primero (al que se conecta por TCP) al
    /// último (el que abre el canal hacia el destino). Vacía si es conexión directa.
    pub fn resolve_jumps(&self, id: &str) -> Result<Vec<Resolved>> {
        let target = self.resolve(id)?;
        let mut chain = Vec::new();
        let mut seen = HashSet::from([target.id.clone()]);
        let mut next = target.jump;
        while let Some(jid) = next {
            let node = self
                .get(&jid)
                .filter(|n| n.kind == NodeKind::Session)
                .ok_or_else(|| ProfileError::JumpMissing(jid.clone()))?;
            if !seen.insert(jid.clone()) {
                return Err(ProfileError::JumpCycle(node.name.clone()));
            }
            if chain.len() >= MAX_JUMPS {
                return Err(ProfileError::JumpTooDeep);
            }
            let r = self.resolve(&jid)?;
            if r.protocol != Protocol::Ssh {
                return Err(ProfileError::JumpNotSsh(r.name));
            }
            next = r.jump.clone();
            chain.push(r);
        }
        chain.reverse();
        // "Salir por el proxy X y entrar por el bastión Y": si el primer salto no dice nada
        // de proxies, usa el de la sesión.
        if let Some(first) = chain.first_mut()
            && first.sources.get("proxy") == Some(&Source::Default)
        {
            first.proxy = target.proxy;
        }
        Ok(chain)
    }

    /// Búsqueda difusa de sesiones por nombre, carpeta y host (paleta Ctrl+K).
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let q = query.trim().to_lowercase();
        let mut hits: Vec<SearchHit> = self
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Session)
            .filter_map(|n| {
                let path: Vec<String> = self
                    .ancestors(&n.id)
                    .map(|a| a.name.clone())
                    .collect::<Vec<_>>();
                let path: Vec<String> = path.into_iter().rev().collect();
                let host = self.resolve(&n.id).ok().map(|r| r.host);
                let score = if q.is_empty() {
                    0
                } else {
                    let name_score = fuzzy_score(&q, &n.name.to_lowercase()).map(|s| s + 20);
                    let host_score = host
                        .as_deref()
                        .and_then(|h| fuzzy_score(&q, &h.to_lowercase()).map(|s| s + 10));
                    let full = format!("{} {}", path.join(" "), n.name).to_lowercase();
                    let path_score = fuzzy_score(&q, &full);
                    name_score.max(host_score).max(path_score)?
                };
                Some(SearchHit {
                    id: n.id.clone(),
                    name: n.name.clone(),
                    path,
                    host,
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
        hits.truncate(limit);
        hits
    }

    fn new_id(&self) -> NodeId {
        loop {
            let mut b = [0u8; 6];
            getrandom::fill(&mut b).expect("el sistema no ofrece aleatoriedad");
            let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
            if self.get(&id).is_none() {
                return id;
            }
        }
    }
}

/// Escribe en un temporal y lo renombra: un corte nunca deja el archivo a medias.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn validate(settings: &Settings) -> Result<()> {
    for t in settings.tunnels.iter().flatten() {
        t.validate()?;
    }
    if let Some(p) = &settings.proxy {
        p.validate()?;
    }
    Ok(())
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        Err(ProfileError::EmptyName)
    } else {
        Ok(name.to_string())
    }
}

fn camel(snake: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in snake.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Subsecuencia con bonificación por coincidencias seguidas, al inicio de palabra y por
/// subcadena exacta. `None` si no todas las letras de la consulta aparecen en orden.
fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    if text.contains(query) {
        let start_bonus = if text.starts_with(query) { 30 } else { 0 };
        return Some(100 + start_bonus - text.len() as i32 / 4);
    }
    let mut score = 0;
    let mut prev_match = false;
    let mut prev_char = ' ';
    let mut chars = text.chars();
    for qc in query.chars().filter(|c| !c.is_whitespace()) {
        loop {
            let c = chars.next()?;
            if c == qc {
                score += 1;
                if prev_match {
                    score += 3;
                }
                if !prev_char.is_alphanumeric() {
                    score += 4;
                }
                prev_match = true;
                prev_char = c;
                break;
            }
            prev_match = false;
            prev_char = c;
        }
    }
    Some(score)
}

#[cfg(test)]
mod tests;
