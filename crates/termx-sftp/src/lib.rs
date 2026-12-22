//! # termx-sftp
//!
//! Explorador SFTP sobre la misma conexión SSH de la pestaña (un canal más, sin volver
//! a autenticar), como el panel lateral de MobaXterm.
//!
//! * Listar, crear carpetas, renombrar/mover y borrar (también carpetas con contenido).
//! * Subir y bajar archivos o carpetas completas con progreso y cancelación. Las
//!   descargas se escriben en `nombre.part` y se renombran al terminar: un corte nunca
//!   deja un archivo a medias con el nombre bueno.
//!
//! Las rutas remotas son POSIX (`/home/ops/x.cfg`) aunque TermX corra en Windows.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpProtoError;
use russh_sftp::protocol::{FileType, StatusCode};
use serde::Serialize;
use termx_ssh::{SshConnection, SshError};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

const CHUNK: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SftpError {
    #[error("{0}")]
    Ssh(#[from] SshError),
    #[error("no existe: {0}")]
    NotFound(String),
    #[error("permiso denegado: {0}")]
    PermissionDenied(String),
    #[error("ya existe: {0}")]
    Exists(String),
    #[error("SFTP: {0}")]
    Protocol(String),
    #[error("archivo local: {0}")]
    Local(#[from] std::io::Error),
    #[error("transferencia cancelada")]
    Cancelled,
    #[error("el servidor no ofrece SFTP: {0}")]
    Unavailable(String),
}

pub type Result<T> = std::result::Result<T, SftpError>;

fn classify(path: &str, e: SftpProtoError) -> SftpError {
    match e {
        SftpProtoError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => SftpError::NotFound(path.to_string()),
            StatusCode::PermissionDenied => SftpError::PermissionDenied(path.to_string()),
            _ if s.error_message.to_ascii_lowercase().contains("exist") => {
                SftpError::Exists(path.to_string())
            }
            _ => SftpError::Protocol(format!("{path}: {}", s.error_message)),
        },
        other => SftpError::Protocol(format!("{path}: {other}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Dir,
    File,
    Link,
    Other,
}

/// Una entrada de un directorio remoto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    /// Segundos Unix.
    pub modified: Option<u64>,
    /// Bits de permisos POSIX (`0o755`), si el servidor los da.
    pub permissions: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// Ruta absoluta normalizada por el servidor.
    pub path: String,
    /// Carpetas primero, luego por nombre (sin distinguir mayúsculas).
    pub entries: Vec<Entry>,
}

/// Avance de una transferencia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Archivo en curso (ruta relativa al origen).
    pub current: String,
    pub done: u64,
    pub total: u64,
    pub files_done: u32,
    pub files_total: u32,
}

/// Une una carpeta remota y un nombre.
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Carpeta padre de una ruta remota (`/` se queda en `/`).
pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None if path.starts_with('/') => "/".into(),
        Some(i) => trimmed[..i].to_string(),
        None => ".".into(),
    }
}

fn base_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_string()
}

/// Cliente SFTP de una sesión.
pub struct SftpClient {
    session: SftpSession,
}

impl SftpClient {
    /// Abre el subsistema `sftp` en la conexión (un canal nuevo).
    pub async fn open(conn: &SshConnection) -> Result<Self> {
        let stream = conn
            .open_subsystem("sftp")
            .await
            .map_err(|e| SftpError::Unavailable(e.to_string()))?;
        let session = SftpSession::new(stream)
            .await
            .map_err(|e| SftpError::Unavailable(e.to_string()))?;
        Ok(Self { session })
    }

    /// Carpeta inicial (home del usuario).
    pub async fn home(&self) -> Result<String> {
        self.session
            .canonicalize(".")
            .await
            .map(|s| s.to_string())
            .map_err(|e| classify(".", e))
    }

    pub async fn list(&self, path: &str) -> Result<Listing> {
        let path = self
            .session
            .canonicalize(path)
            .await
            .map_err(|e| classify(path, e))?
            .to_string();
        let dir = self
            .session
            .read_dir(path.as_str())
            .await
            .map_err(|e| classify(&path, e))?;
        let mut entries: Vec<Entry> = dir
            .filter_map(|e| {
                let name = e.file_name().to_string();
                if name == "." || name == ".." {
                    return None;
                }
                let meta = e.metadata();
                let kind = match e.file_type() {
                    FileType::Dir => EntryKind::Dir,
                    FileType::File => EntryKind::File,
                    FileType::Symlink => EntryKind::Link,
                    FileType::Other => EntryKind::Other,
                };
                Some(Entry {
                    name,
                    kind,
                    size: meta.size.unwrap_or(0),
                    modified: meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs()),
                    permissions: meta.permissions.map(|p| p & 0o7777),
                })
            })
            .collect();
        entries.sort_by(|a, b| {
            (a.kind != EntryKind::Dir)
                .cmp(&(b.kind != EntryKind::Dir))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(Listing { path, entries })
    }

    /// Últimos `max` bytes de un archivo pequeño (historial de la shell).
    pub async fn read_tail(&self, path: &str, max: u64) -> Result<Vec<u8>> {
        let mut file = self
            .session
            .open(path)
            .await
            .map_err(|e| classify(path, e))?;
        let size = file
            .metadata()
            .await
            .map_err(|e| classify(path, e))?
            .size
            .unwrap_or(0);
        let start = size.saturating_sub(max);
        if start > 0 {
            file.seek(std::io::SeekFrom::Start(start)).await?;
        }
        let mut out = Vec::new();
        file.take(max).read_to_end(&mut out).await?;
        // La primera línea casi seguro está cortada.
        if start > 0
            && let Some(nl) = out.iter().position(|b| *b == b'\n')
        {
            out.drain(..=nl);
        }
        Ok(out)
    }

    pub async fn mkdir(&self, path: &str) -> Result<()> {
        self.session
            .create_dir(path)
            .await
            .map_err(|e| classify(path, e))
    }

    /// Renombrar o mover. No sobrescribe: si el destino existe, error.
    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        if self.session.try_exists(to).await.unwrap_or(false) {
            return Err(SftpError::Exists(to.to_string()));
        }
        self.session
            .rename(from, to)
            .await
            .map_err(|e| classify(from, e))
    }

    /// Borra un archivo, o una carpeta con todo su contenido. Devuelve cuántas
    /// entradas borró.
    pub async fn remove(&self, path: &str) -> Result<u32> {
        let meta = self
            .session
            .symlink_metadata(path)
            .await
            .map_err(|e| classify(path, e))?;
        if !meta.is_dir() {
            self.session
                .remove_file(path)
                .await
                .map_err(|e| classify(path, e))?;
            return Ok(1);
        }
        // Recorrido iterativo: primero se vacían las carpetas, luego se borran de la
        // más profunda a la raíz.
        let mut count = 0;
        let mut dirs = vec![path.to_string()];
        let mut stack = vec![path.to_string()];
        while let Some(dir) = stack.pop() {
            for e in self.list(&dir).await?.entries {
                let child = join(&dir, &e.name);
                if e.kind == EntryKind::Dir {
                    dirs.push(child.clone());
                    stack.push(child);
                } else {
                    self.session
                        .remove_file(child.as_str())
                        .await
                        .map_err(|err| classify(&child, err))?;
                    count += 1;
                }
            }
        }
        for dir in dirs.iter().rev() {
            self.session
                .remove_dir(dir.as_str())
                .await
                .map_err(|e| classify(dir, e))?;
            count += 1;
        }
        Ok(count)
    }

    /// Baja `remote` (archivo o carpeta) dentro de la carpeta local `local_dir`.
    /// Devuelve la ruta local creada.
    pub async fn download(
        &self,
        remote: &str,
        local_dir: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(&Progress),
    ) -> Result<PathBuf> {
        let name = base_name(remote);
        let target = local_dir.join(&name);
        // Plan: lista de (remoto, local, tamaño) y carpetas a crear.
        let mut files: Vec<(String, PathBuf, u64, String)> = Vec::new();
        let mut dirs: Vec<PathBuf> = Vec::new();
        let meta = self
            .session
            .metadata(remote)
            .await
            .map_err(|e| classify(remote, e))?;
        if meta.is_dir() {
            dirs.push(target.clone());
            let mut stack = vec![(remote.to_string(), target.clone(), name.clone())];
            while let Some((rdir, ldir, rel)) = stack.pop() {
                for e in self.list(&rdir).await?.entries {
                    let r = join(&rdir, &e.name);
                    let l = ldir.join(&e.name);
                    let rel = format!("{rel}/{}", e.name);
                    match e.kind {
                        EntryKind::Dir => {
                            dirs.push(l.clone());
                            stack.push((r, l, rel));
                        }
                        EntryKind::File => files.push((r, l, e.size, rel)),
                        // Enlaces y especiales no se siguen (evita bucles y /dev).
                        _ => {}
                    }
                }
            }
        } else {
            files.push((
                remote.to_string(),
                target.clone(),
                meta.size.unwrap_or(0),
                name,
            ));
        }
        let mut p = Progress {
            current: String::new(),
            done: 0,
            total: files.iter().map(|f| f.2).sum(),
            files_done: 0,
            files_total: files.len() as u32,
        };
        progress(&p);
        for d in &dirs {
            tokio::fs::create_dir_all(d).await?;
        }
        let mut buf = vec![0u8; CHUNK];
        for (r, l, _, rel) in files {
            p.current = rel;
            progress(&p);
            let part = part_path(&l);
            let result = async {
                let mut src = self
                    .session
                    .open(r.as_str())
                    .await
                    .map_err(|e| classify(&r, e))?;
                let mut dst = tokio::fs::File::create(&part).await?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(SftpError::Cancelled);
                    }
                    let n = src
                        .read(&mut buf)
                        .await
                        .map_err(|e| SftpError::Protocol(format!("{r}: {e}")))?;
                    if n == 0 {
                        break;
                    }
                    dst.write_all(&buf[..n]).await?;
                    p.done += n as u64;
                    progress(&p);
                }
                dst.flush().await?;
                dst.sync_all().await?;
                drop(dst);
                tokio::fs::rename(&part, &l).await?;
                Ok(())
            }
            .await;
            if let Err(e) = result {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(e);
            }
            p.files_done += 1;
            progress(&p);
        }
        Ok(target)
    }

    /// Sube `local` (archivo o carpeta) dentro de la carpeta remota `remote_dir`.
    /// No sobrescribe: si ya existe algo con ese nombre, error antes de empezar.
    /// Devuelve la ruta remota creada.
    pub async fn upload(
        &self,
        local: &Path,
        remote_dir: &str,
        cancel: &AtomicBool,
        mut progress: impl FnMut(&Progress),
    ) -> Result<String> {
        let name = local
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| SftpError::Protocol(format!("ruta sin nombre: {}", local.display())))?;
        let target = join(remote_dir, &name);
        if self
            .session
            .try_exists(target.as_str())
            .await
            .unwrap_or(false)
        {
            return Err(SftpError::Exists(target));
        }
        let mut files: Vec<(PathBuf, String, u64, String)> = Vec::new();
        let mut dirs: Vec<String> = Vec::new();
        let meta = tokio::fs::metadata(local).await?;
        if meta.is_dir() {
            dirs.push(target.clone());
            let mut stack = vec![(local.to_path_buf(), target.clone(), name.clone())];
            while let Some((ldir, rdir, rel)) = stack.pop() {
                let mut rd = tokio::fs::read_dir(&ldir).await?;
                while let Some(e) = rd.next_entry().await? {
                    let n = e.file_name().to_string_lossy().to_string();
                    let ft = e.file_type().await?;
                    let r = join(&rdir, &n);
                    let rel = format!("{rel}/{n}");
                    if ft.is_dir() {
                        dirs.push(r.clone());
                        stack.push((e.path(), r, rel));
                    } else if ft.is_file() {
                        files.push((e.path(), r, e.metadata().await?.len(), rel));
                    }
                }
            }
        } else {
            files.push((local.to_path_buf(), target.clone(), meta.len(), name));
        }
        let mut p = Progress {
            current: String::new(),
            done: 0,
            total: files.iter().map(|f| f.2).sum(),
            files_done: 0,
            files_total: files.len() as u32,
        };
        progress(&p);
        for d in &dirs {
            self.mkdir(d).await?;
        }
        let mut buf = vec![0u8; CHUNK];
        for (l, r, _, rel) in files {
            p.current = rel;
            progress(&p);
            let result = async {
                let mut src = tokio::fs::File::open(&l).await?;
                let mut dst = self
                    .session
                    .create(r.as_str())
                    .await
                    .map_err(|e| classify(&r, e))?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(SftpError::Cancelled);
                    }
                    let n = src.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    dst.write_all(&buf[..n])
                        .await
                        .map_err(|e| SftpError::Protocol(format!("{r}: {e}")))?;
                    p.done += n as u64;
                    progress(&p);
                }
                dst.shutdown()
                    .await
                    .map_err(|e| SftpError::Protocol(format!("{r}: {e}")))?;
                Ok(())
            }
            .await;
            if let Err(e) = result {
                // No dejar un archivo remoto a medias.
                let _ = self.session.remove_file(r.as_str()).await;
                return Err(e);
            }
            p.files_done += 1;
            progress(&p);
        }
        Ok(target)
    }

    pub async fn close(&self) {
        let _ = self.session.close().await;
    }
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths() {
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(join("/home/ops", "a.cfg"), "/home/ops/a.cfg");
        assert_eq!(join(".", "a"), "a");
        assert_eq!(parent("/home/ops/a.cfg"), "/home/ops");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(parent("/home/ops/"), "/home");
        assert_eq!(base_name("/home/ops/"), "ops");
        assert_eq!(
            part_path(Path::new("/tmp/x.cfg")),
            PathBuf::from("/tmp/x.cfg.part")
        );
    }
}
