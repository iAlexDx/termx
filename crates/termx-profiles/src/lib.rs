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

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use termx_fingerprint::ManualHint;

pub type NodeId = String;

const VERSION: u32 = 1;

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
    },
}

/// Propiedades heredables. `None` = heredar de la carpeta padre.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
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
    /// Reconectar solo si la conexión se pierde (no tras un `exit`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_reconnect: Option<bool>,
    /// Color de la pestaña (`#rrggbb`), útil para marcar producción.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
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
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub auth: AuthSetting,
    pub legacy_algorithms: bool,
    pub device: Option<ManualHint>,
    pub term: String,
    pub keepalive_secs: u32,
    pub logging: bool,
    pub log_dir: Option<String>,
    pub auto_reconnect: bool,
    pub color: Option<String>,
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
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| ProfileError::Corrupt(e.to_string()))?;
        let tmp = path.with_extension("tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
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

    /// Cambia nombre, propiedades y notas.
    pub fn update(
        &mut self,
        id: &str,
        name: &str,
        settings: Settings,
        notes: String,
    ) -> Result<()> {
        let name = clean_name(name)?;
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

        let host = pick!(host).filter(|h| !h.trim().is_empty());
        let resolved = Resolved {
            id: node.id.clone(),
            name: node.name.clone(),
            path,
            host: String::new(),
            port: pick!(port).unwrap_or(22),
            username: pick!(username).filter(|u| !u.is_empty()),
            auth: pick!(auth).unwrap_or(AuthSetting::Prompt),
            legacy_algorithms: pick!(legacy_algorithms).unwrap_or(false),
            device: pick!(device),
            term: pick!(term).unwrap_or_else(|| "xterm-256color".into()),
            keepalive_secs: pick!(keepalive_secs).unwrap_or(30),
            logging: pick!(logging).unwrap_or(false),
            log_dir: pick!(log_dir).filter(|d| !d.is_empty()),
            auto_reconnect: pick!(auto_reconnect).unwrap_or(false),
            color: pick!(color),
            sources,
        };
        let host = host.ok_or(ProfileError::MissingHost)?;
        Ok(Resolved { host, ..resolved })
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
