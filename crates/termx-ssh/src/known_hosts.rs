//! `known_hosts` propio de TermX y verificación TOFU (*trust on first use*).
//!
//! El archivo usa el formato de OpenSSH (`host key-type base64`, `[host]:port` si el
//! puerto no es 22), pero vive en el directorio de datos de la app: TermX nunca
//! modifica `~/.ssh/known_hosts` del usuario.
//!
//! Flujo de [`TofuVerifier`]:
//!
//! | Estado en el archivo | Acción |
//! |---|---|
//! | Llave conocida | Conecta sin preguntar |
//! | Host desconocido | Pregunta: rechazar · aceptar una vez · aceptar y guardar |
//! | Llave distinta a la guardada | Pregunta con aviso de posible ataque *man-in-the-middle* |
//!
//! Toda la E/S de archivo va a `spawn_blocking`: el runtime nunca espera al disco.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use russh::keys::{HashAlg, PublicKey, parse_public_key_base64};

use crate::HostKeyVerifier;

/// Resultado de buscar una llave en el archivo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyStatus {
    /// La llave coincide con una guardada para ese host.
    Known,
    /// No hay ninguna llave de ese tipo guardada para el host.
    Unknown,
    /// Hay una llave del mismo tipo para el host y es otra.
    Changed {
        /// Línea (desde 1) de la llave guardada.
        line: usize,
        /// Huella `SHA256:...` de la llave guardada.
        previous_fingerprint: String,
    },
}

/// Una línea del archivo, para listarla o borrarla desde la UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHostEntry {
    pub line: usize,
    /// Patrón tal como está en el archivo: `10.0.0.1`, `[sw1]:2222`, `a,b`…
    pub hosts: String,
    pub algorithm: String,
    pub fingerprint: String,
}

/// Archivo `known_hosts` en una ruta concreta.
#[derive(Debug, Clone)]
pub struct KnownHosts {
    path: PathBuf,
}

/// Nombre que se escribe en el archivo para un host y puerto.
pub fn host_pattern(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

impl KnownHosts {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Busca la llave. Un archivo inexistente equivale a vacío.
    pub fn check(&self, host: &str, port: u16, key: &PublicKey) -> io::Result<HostKeyStatus> {
        let pattern = host_pattern(host, port);
        let mut changed = None;
        for (line, hosts, recorded) in self.parsed_lines()? {
            if !matches_host(&hosts, &pattern) || recorded.algorithm() != key.algorithm() {
                continue;
            }
            if recorded.key_data() == key.key_data() {
                return Ok(HostKeyStatus::Known);
            }
            changed.get_or_insert(HostKeyStatus::Changed {
                line,
                previous_fingerprint: fingerprint(&recorded),
            });
        }
        Ok(changed.unwrap_or(HostKeyStatus::Unknown))
    }

    /// Guarda la llave y reemplaza cualquier otra del mismo tipo para ese host.
    pub fn learn(&self, host: &str, port: u16, key: &PublicKey) -> io::Result<()> {
        let pattern = host_pattern(host, port);
        let algorithm = key.algorithm();
        self.rewrite(|hosts, recorded| {
            !(hosts == pattern && recorded.is_some_and(|k| k.algorithm() == algorithm))
        })?;
        let encoded = key
            .to_openssh()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        // `to_openssh` = "tipo base64 [comentario]": nos quedamos con tipo y base64.
        let mut parts = encoded.split_whitespace();
        let (kind, data) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let mut text = self.read_text()?;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("{pattern} {kind} {data}\n"));
        self.write_text(&text)
    }

    /// Borra todas las llaves guardadas para el host. Devuelve cuántas borró.
    pub fn forget(&self, host: &str, port: u16) -> io::Result<usize> {
        let pattern = host_pattern(host, port);
        self.rewrite(|hosts, _| hosts != pattern)
    }

    /// Borra una línea concreta (desde 1), la que muestra [`KnownHosts::entries`].
    pub fn remove_line(&self, line: usize) -> io::Result<bool> {
        let text = self.read_text()?;
        let mut removed = false;
        let kept: Vec<&str> = text
            .lines()
            .enumerate()
            .filter(|(i, _)| {
                let hit = i + 1 == line;
                removed |= hit;
                !hit
            })
            .map(|(_, l)| l)
            .collect();
        if removed {
            self.write_text(&join_lines(&kept))?;
        }
        Ok(removed)
    }

    pub fn entries(&self) -> io::Result<Vec<KnownHostEntry>> {
        Ok(self
            .parsed_lines()?
            .into_iter()
            .map(|(line, hosts, key)| KnownHostEntry {
                line,
                hosts,
                algorithm: key.algorithm().to_string(),
                fingerprint: fingerprint(&key),
            })
            .collect())
    }

    fn read_text(&self) -> io::Result<String> {
        match std::fs::read_to_string(&self.path) {
            Ok(t) => Ok(t),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    /// Escritura atómica: archivo temporal + rename. Un corte de luz no deja el archivo a medias.
    fn write_text(&self, text: &str) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)
    }

    /// Conserva las líneas para las que `keep(hosts, llave)` es `true`. Comentarios y
    /// líneas que no se entienden se conservan siempre.
    fn rewrite(&self, keep: impl Fn(&str, Option<&PublicKey>) -> bool) -> io::Result<usize> {
        let text = self.read_text()?;
        let mut removed = 0;
        let kept: Vec<&str> = text
            .lines()
            .filter(|l| match parse_line(l) {
                Some((hosts, key)) if !keep(hosts, Some(&key)) => {
                    removed += 1;
                    false
                }
                _ => true,
            })
            .collect();
        if removed > 0 {
            self.write_text(&join_lines(&kept))?;
        }
        Ok(removed)
    }

    fn parsed_lines(&self) -> io::Result<Vec<(usize, String, PublicKey)>> {
        Ok(self
            .read_text()?
            .lines()
            .enumerate()
            .filter_map(|(i, l)| parse_line(l).map(|(h, k)| (i + 1, h.to_string(), k)))
            .collect())
    }
}

fn join_lines(lines: &[&str]) -> String {
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// `hosts tipo base64 [comentario]`. Ignora comentarios, marcadores (`@revoked`…) y
/// hosts con hash (`|1|…`), que TermX no escribe.
fn parse_line(line: &str) -> Option<(&str, PublicKey)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
        return None;
    }
    let mut parts = line.split_whitespace();
    let hosts = parts.next()?;
    let _kind = parts.next()?;
    let key = parse_public_key_base64(parts.next()?).ok()?;
    Some((hosts, key))
}

fn matches_host(hosts: &str, pattern: &str) -> bool {
    hosts.split(',').any(|h| h == pattern)
}

/// Lo que se pregunta al usuario cuando la llave no es conocida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyQuestion {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    /// `Some` si había otra llave guardada: posible ataque o equipo reinstalado.
    pub previous_fingerprint: Option<String>,
}

/// Respuesta del usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyDecision {
    Reject,
    /// Conectar esta vez sin guardar la llave.
    AcceptOnce,
    /// Conectar y guardar (o reemplazar) la llave en `known_hosts`.
    AcceptAndSave,
}

/// Quien responde la pregunta: un diálogo en la app, un prompt en el CLI, un valor fijo en tests.
#[async_trait::async_trait]
pub trait HostKeyPrompt: Send + Sync + 'static {
    async fn ask(&self, question: HostKeyQuestion) -> HostKeyDecision;
}

/// Verificador TOFU: `known_hosts` + pregunta al usuario cuando hace falta.
pub struct TofuVerifier<P> {
    known_hosts: Arc<KnownHosts>,
    prompt: P,
}

impl<P: HostKeyPrompt> TofuVerifier<P> {
    pub fn new(known_hosts: Arc<KnownHosts>, prompt: P) -> Self {
        Self {
            known_hosts,
            prompt,
        }
    }
}

#[async_trait::async_trait]
impl<P: HostKeyPrompt> HostKeyVerifier for TofuVerifier<P> {
    async fn verify(&self, host: &str, port: u16, key: &PublicKey) -> bool {
        let kh = self.known_hosts.clone();
        let (h, k) = (host.to_string(), key.clone());
        let status = tokio::task::spawn_blocking(move || kh.check(&h, port, &k)).await;
        let previous_fingerprint = match status {
            Ok(Ok(HostKeyStatus::Known)) => return true,
            Ok(Ok(HostKeyStatus::Unknown)) => None,
            Ok(Ok(HostKeyStatus::Changed {
                previous_fingerprint,
                ..
            })) => Some(previous_fingerprint),
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "no se pudo leer known_hosts; se pregunta al usuario");
                None
            }
            Err(_) => return false,
        };
        let question = HostKeyQuestion {
            host: host.to_string(),
            port,
            algorithm: key.algorithm().to_string(),
            fingerprint: fingerprint(key),
            previous_fingerprint,
        };
        match self.prompt.ask(question).await {
            HostKeyDecision::Reject => false,
            HostKeyDecision::AcceptOnce => true,
            HostKeyDecision::AcceptAndSave => {
                let kh = self.known_hosts.clone();
                let (h, k) = (host.to_string(), key.clone());
                match tokio::task::spawn_blocking(move || kh.learn(&h, port, &k)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::warn!(error = %e, "no se pudo guardar en known_hosts"),
                    Err(e) => tracing::warn!(error = %e, "tarea de known_hosts abortada"),
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::{Algorithm, PrivateKey};

    fn key() -> PublicKey {
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone()
    }

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termx-kh-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        dir.join(name)
    }

    #[test]
    fn unknown_learn_known_changed_forget() {
        let kh = KnownHosts::new(temp_file("known_hosts"));
        let (a, b) = (key(), key());
        assert_eq!(kh.check("sw1", 22, &a).unwrap(), HostKeyStatus::Unknown);

        kh.learn("sw1", 22, &a).unwrap();
        kh.learn("10.0.0.2", 2222, &b).unwrap();
        assert_eq!(kh.check("sw1", 22, &a).unwrap(), HostKeyStatus::Known);
        assert_eq!(
            kh.check("10.0.0.2", 2222, &b).unwrap(),
            HostKeyStatus::Known
        );
        assert_eq!(
            kh.check("10.0.0.2", 22, &b).unwrap(),
            HostKeyStatus::Unknown,
            "el puerto forma parte de la identidad"
        );

        match kh.check("sw1", 22, &b).unwrap() {
            HostKeyStatus::Changed {
                line,
                previous_fingerprint,
            } => {
                assert_eq!(line, 1);
                assert_eq!(previous_fingerprint, fingerprint(&a));
            }
            other => panic!("se esperaba Changed: {other:?}"),
        }

        // Aceptar la nueva llave reemplaza la anterior, no la duplica.
        kh.learn("sw1", 22, &b).unwrap();
        assert_eq!(kh.check("sw1", 22, &b).unwrap(), HostKeyStatus::Known);
        assert_eq!(kh.entries().unwrap().len(), 2);

        assert_eq!(kh.forget("sw1", 22).unwrap(), 1);
        assert_eq!(kh.check("sw1", 22, &b).unwrap(), HostKeyStatus::Unknown);
        let entries = kh.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].hosts, "[10.0.0.2]:2222");
        assert!(kh.remove_line(entries[0].line).unwrap());
        assert!(kh.entries().unwrap().is_empty());
    }

    #[test]
    fn reads_openssh_lines_and_keeps_comments() {
        let path = temp_file("known_hosts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let a = key();
        let line = a.to_openssh().unwrap();
        std::fs::write(
            &path,
            format!("# comentario\nrouter,10.1.1.1 {line}\n|1|abc=|def= ssh-ed25519 AAAA\n"),
        )
        .unwrap();
        let kh = KnownHosts::new(&path);
        assert_eq!(kh.check("10.1.1.1", 22, &a).unwrap(), HostKeyStatus::Known);
        assert_eq!(kh.check("router", 22, &a).unwrap(), HostKeyStatus::Known);
        kh.learn("otro", 22, &key()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# comentario\n"));
        assert!(text.contains("|1|abc="), "líneas con hash se conservan");
    }
}
