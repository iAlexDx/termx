//! Edición de TermX (Full o Lite) y modo portable.
//!
//! * La edición se fija al compilar con la feature de Cargo `lite`. Qué funciones deja fuera
//!   cada una está en `editions.json` (junto a `Cargo.toml`): el recorte se cambia ahí, sin
//!   tocar código. Los comandos de una función fuera de la edición devuelven `notInEdition`
//!   y la UI esconde sus botones.
//! * Esto es independiente de la licencia (Free/Pro/Enterprise): una función tiene que estar
//!   en la edición **y** en el nivel de la licencia.
//! * Portable: los datos (bóveda, perfiles, known_hosts, licencia, registros y los datos del
//!   webview) van en `TermX-data/`, junto al ejecutable, en lugar del directorio del SO. Lite
//!   siempre es portable (feature `portable`); cualquier compilación lo es también si junto al
//!   ejecutable hay un archivo `TermX.portable`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::commands::error::CmdError;

/// Carpeta de datos del modo portable, junto al ejecutable.
pub const PORTABLE_DIR: &str = "TermX-data";
/// Archivo que convierte en portable una compilación normal.
pub const PORTABLE_MARKER: &str = "TermX.portable";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Edition {
    Full,
    Lite,
}

impl Edition {
    pub const fn current() -> Self {
        if cfg!(feature = "lite") {
            Edition::Lite
        } else {
            Edition::Full
        }
    }
}

/// Funciones que una edición puede dejar fuera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
    /// Copiloto de IA local.
    Ai,
    /// Multi-Exec y teclado espejo.
    MultiExec,
    /// Scripts Lua/Python.
    Scripting,
    Sftp,
    /// Túneles L/R/D (los del perfil y los abiertos a mano).
    Tunnels,
    Serial,
    Telnet,
    /// Actualizaciones automáticas (un portable no tiene instalador que reemplazar).
    Updater,
}

#[cfg(test)]
impl Capability {
    pub const ALL: [Capability; 8] = [
        Capability::Ai,
        Capability::MultiExec,
        Capability::Scripting,
        Capability::Sftp,
        Capability::Tunnels,
        Capability::Serial,
        Capability::Telnet,
        Capability::Updater,
    ];
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EditionSpec {
    disabled: Vec<Capability>,
}

#[derive(Debug, Deserialize)]
struct EditionsFile {
    full: EditionSpec,
    lite: EditionSpec,
}

fn parse(json: &str, edition: Edition) -> Result<Vec<Capability>, serde_json::Error> {
    let file: EditionsFile = serde_json::from_str(json)?;
    Ok(match edition {
        Edition::Full => file.full.disabled,
        Edition::Lite => file.lite.disabled,
    })
}

static DISABLED: LazyLock<Vec<Capability>> = LazyLock::new(|| {
    // Un test comprueba que el archivo es válido: aquí no puede fallar en una compilación probada.
    parse(include_str!("../editions.json"), Edition::current()).expect("editions.json inválido")
});

/// Funciones que esta compilación deja fuera.
pub fn disabled() -> &'static [Capability] {
    &DISABLED
}

pub fn has(cap: Capability) -> bool {
    !disabled().contains(&cap)
}

/// Error `notInEdition` si esta edición deja fuera `cap`.
pub fn require(cap: Capability) -> Result<(), CmdError> {
    if has(cap) {
        Ok(())
    } else {
        Err(CmdError::new(
            "notInEdition",
            format!(
                "{cap:?} no está en la edición {:?} de TermX",
                Edition::current()
            ),
        ))
    }
}

/// Raíz del modo portable: la carpeta donde el usuario dejó TermX.
///
/// * Linux AppImage: el ejecutable corre desde un montaje de solo lectura; la carpeta es la
///   del archivo `.AppImage` (variable `APPIMAGE`).
/// * macOS: el ejecutable está en `TermX Lite.app/Contents/MacOS`; la carpeta es la que
///   contiene el `.app`.
/// * Windows y el resto: la carpeta del ejecutable.
pub fn portable_root(exe: &Path, appimage: Option<&Path>) -> Option<PathBuf> {
    if let Some(image) = appimage.filter(|p| !p.as_os_str().is_empty()) {
        return image.parent().map(Path::to_path_buf);
    }
    if let Some(app) = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")))
    {
        return app.parent().map(Path::to_path_buf);
    }
    exe.parent().map(Path::to_path_buf)
}

/// Dónde guarda TermX sus datos y por qué.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataLocation {
    pub dir: PathBuf,
    pub portable: bool,
    /// Se pidió portable pero la carpeta no es escribible (p. ej. un `.app` en cuarentena o un
    /// USB protegido): se usa el directorio del SO y la UI lo avisa.
    pub portable_error: Option<String>,
}

/// Elige el directorio de datos. Orden: `TERMX_DATA_DIR` (pruebas), portable (feature o
/// archivo `TermX.portable` junto al ejecutable) y, si no, `system` (directorio del SO).
pub fn data_location(
    env_dir: Option<PathBuf>,
    exe: Option<PathBuf>,
    appimage: Option<PathBuf>,
    system: impl FnOnce() -> Option<PathBuf>,
) -> Result<DataLocation, String> {
    if let Some(dir) = env_dir.filter(|d| !d.as_os_str().is_empty()) {
        return Ok(DataLocation {
            dir,
            portable: false,
            portable_error: None,
        });
    }
    let root = exe
        .as_deref()
        .and_then(|e| portable_root(e, appimage.as_deref()));
    let wants_portable = cfg!(feature = "portable")
        || root
            .as_ref()
            .is_some_and(|r| r.join(PORTABLE_MARKER).is_file());
    let mut portable_error = None;
    if wants_portable {
        match root {
            Some(root) => {
                let dir = root.join(PORTABLE_DIR);
                match writable(&dir) {
                    Ok(()) => {
                        return Ok(DataLocation {
                            dir,
                            portable: true,
                            portable_error: None,
                        });
                    }
                    Err(e) => portable_error = Some(format!("{}: {e}", dir.display())),
                }
            }
            None => portable_error = Some("no se encontró la carpeta del ejecutable".into()),
        }
        tracing::warn!(error = ?portable_error, "modo portable no disponible: se usa el directorio del SO");
    }
    let dir = system().ok_or("no se encontró el directorio de datos del sistema")?;
    Ok(DataLocation {
        dir,
        portable: false,
        portable_error,
    })
}

fn writable(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(".termx-write-test");
    std::fs::write(&probe, b"ok")?;
    std::fs::remove_file(probe)
}

/// Lo que la UI necesita saber de la edición y del modo portable.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditionInfo {
    pub edition: Edition,
    pub disabled: Vec<Capability>,
    #[serde(flatten)]
    pub data: DataLocation,
}

#[tauri::command]
pub fn app_edition(data: tauri::State<'_, DataLocation>) -> EditionInfo {
    EditionInfo {
        edition: Edition::current(),
        disabled: disabled().to_vec(),
        data: data.inner().clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions_json_is_valid_for_both_editions() {
        let json = include_str!("../editions.json");
        parse(json, Edition::Full).unwrap();
        parse(json, Edition::Lite).unwrap();
        // Forzar la carga de la compilación actual (la que usa la app).
        let _ = disabled();
    }

    #[test]
    fn unknown_capability_is_rejected() {
        let json = r#"{"full":{"disabled":[]},"lite":{"disabled":["teleport"]}}"#;
        assert!(parse(json, Edition::Lite).is_err());
    }

    #[test]
    fn capability_names_match_the_ui() {
        let names: Vec<String> = Capability::ALL
            .iter()
            .map(|c| serde_json::to_string(c).unwrap())
            .collect();
        assert_eq!(
            names.join(","),
            r#""ai","multiExec","scripting","sftp","tunnels","serial","telnet","updater""#
        );
    }

    #[test]
    fn require_follows_the_list() {
        for cap in Capability::ALL {
            assert_eq!(require(cap).is_ok(), has(cap));
            if let Err(e) = require(cap) {
                assert_eq!(e.code, "notInEdition");
            }
        }
    }

    #[test]
    fn portable_root_per_platform() {
        // Windows / genérico: carpeta del ejecutable.
        assert_eq!(
            portable_root(Path::new("/usb/TermX Lite/TermX Lite.exe"), None),
            Some(PathBuf::from("/usb/TermX Lite"))
        );
        // AppImage: carpeta del .AppImage, no el montaje temporal.
        assert_eq!(
            portable_root(
                Path::new("/tmp/.mount_TermXa1/usr/bin/termx-desktop"),
                Some(Path::new("/home/ana/apps/TermX-Lite.AppImage"))
            ),
            Some(PathBuf::from("/home/ana/apps"))
        );
        // macOS: la carpeta que contiene el .app.
        assert_eq!(
            portable_root(
                Path::new("/Volumes/USB/TermX Lite.app/Contents/MacOS/termx-desktop"),
                None
            ),
            Some(PathBuf::from("/Volumes/USB"))
        );
        // APPIMAGE vacío no cuenta.
        assert_eq!(
            portable_root(Path::new("/opt/termx/termx"), Some(Path::new(""))),
            Some(PathBuf::from("/opt/termx"))
        );
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("termx-edition-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn env_dir_wins() {
        let loc = data_location(Some("/data/x".into()), Some("/a/b".into()), None, || {
            Some("/sys".into())
        })
        .unwrap();
        assert_eq!(loc.dir, PathBuf::from("/data/x"));
        assert!(!loc.portable);
    }

    #[test]
    fn marker_file_makes_any_build_portable() {
        let root = tmp("marker");
        let exe = root.join("termx");
        std::fs::write(root.join(PORTABLE_MARKER), b"").unwrap();
        let loc = data_location(None, Some(exe), None, || Some("/sys".into())).unwrap();
        assert!(loc.portable);
        assert_eq!(loc.dir, root.join(PORTABLE_DIR));
        assert!(loc.dir.is_dir());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn without_marker_uses_system_dir_unless_portable_build() {
        let root = tmp("nomarker");
        let loc =
            data_location(None, Some(root.join("termx")), None, || Some("/sys".into())).unwrap();
        if cfg!(feature = "portable") {
            assert_eq!(loc.dir, root.join(PORTABLE_DIR));
        } else {
            assert_eq!(loc.dir, PathBuf::from("/sys"));
            assert!(loc.portable_error.is_none());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folder_falls_back_to_system_dir() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp("ro");
        std::fs::write(root.join(PORTABLE_MARKER), b"").unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o555)).unwrap();
        let loc =
            data_location(None, Some(root.join("termx")), None, || Some("/sys".into())).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        // root puede escribir aunque no haya permiso: entonces sí es portable.
        if loc.portable {
            return;
        }
        assert_eq!(loc.dir, PathBuf::from("/sys"));
        assert!(loc.portable_error.is_some());
    }
}
