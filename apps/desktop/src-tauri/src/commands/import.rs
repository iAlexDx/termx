//! Importar sesiones en lote: la plantilla de Excel (.xlsx) o un .csv, o los archivos de otros
//! clientes (crate termx-import: OpenSSH, PuTTY, MobaXterm y SecureCRT). Rust solo lee; la UI
//! valida, muestra la vista previa y crea todo con `profiles_import`.
use std::path::Path;

use calamine::{Reader, open_workbook_auto};
use serde::Serialize;
use termx_import::{Found, Import, ImportError};

use super::{blocking, error::CmdError};

/// Plantilla con la hoja "Sesiones", instrucciones y listas desplegables.
const TEMPLATE: &[u8] = include_bytes!("../../resources/plantilla-sesiones-termx.xlsx");
/// Límite de filas: una importación de más no es un uso razonable de la vista previa.
const MAX_ROWS: usize = 5000;

/// Lo leído: filas de una tabla (cabecera incluida) o sesiones de otro cliente.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ReadResult {
    Table { rows: Vec<Vec<String>> },
    Client(Import),
}

/// Guarda la plantilla donde el usuario eligió.
#[tauri::command]
pub fn sessions_template_save(dest: String) -> Result<(), CmdError> {
    std::fs::write(dest, TEMPLATE)?;
    Ok(())
}

/// Lee un archivo o carpeta. Hojas de cálculo y CSV, por extensión; lo demás, por contenido.
#[tauri::command]
pub async fn sessions_import_read(path: String) -> Result<ReadResult, CmdError> {
    blocking(move || read_any(&path)).await?
}

/// Clientes con sesiones guardadas en este equipo.
#[tauri::command]
pub async fn sessions_import_detect() -> Result<Vec<Found>, CmdError> {
    blocking(termx_import::detect).await
}

fn read_any(path: &str) -> Result<ReadResult, CmdError> {
    let lower = path.to_lowercase();
    let has = |exts: &[&str]| exts.iter().any(|e| lower.ends_with(e));
    let is_table = has(&[".xlsx", ".xls", ".ods", ".csv"])
        || (lower.ends_with(".txt") && !termx_import::recognizes(Path::new(path)));
    if is_table {
        return Ok(ReadResult::Table {
            rows: read_rows(path)?,
        });
    }
    Ok(ReadResult::Client(termx_import::read_found(path)?))
}

impl From<ImportError> for CmdError {
    fn from(e: ImportError) -> Self {
        let code = match e {
            ImportError::Unknown => "importUnknown",
            ImportError::Empty => "importEmpty",
            _ => "importRead",
        };
        Self::new(code, e.to_string())
    }
}

fn read_rows(path: &str) -> Result<Vec<Vec<String>>, CmdError> {
    let lower = path.to_lowercase();
    let mut rows = if lower.ends_with(".csv") || lower.ends_with(".txt") {
        let bytes = std::fs::read(path)?;
        parse_csv(&String::from_utf8_lossy(&bytes))
    } else {
        read_sheet(path)?
    };
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows.truncate(MAX_ROWS + 1);
    Ok(rows)
}

/// Hoja "Sesiones"/"Sessions" si existe; si no, la primera con una columna "Host".
fn read_sheet(path: &str) -> Result<Vec<Vec<String>>, CmdError> {
    let fail = |e: &dyn std::fmt::Display| CmdError::new("importRead", e.to_string());
    let mut wb = open_workbook_auto(path).map_err(|e| fail(&e))?;
    let names = wb.sheet_names().to_vec();
    let mut candidates: Vec<String> = names
        .iter()
        .filter(|n| matches!(n.to_lowercase().as_str(), "sesiones" | "sessions"))
        .cloned()
        .collect();
    candidates.extend(names.iter().cloned());
    for name in candidates {
        let Ok(range) = wb.worksheet_range(&name) else {
            continue;
        };
        let rows: Vec<Vec<String>> = range
            .rows()
            .map(|r| r.iter().map(|c| c.to_string().trim().to_string()).collect())
            .collect();
        let has_host = rows
            .iter()
            .take(10)
            .any(|r| r.iter().any(|c| c.to_lowercase().starts_with("host")));
        if has_host {
            return Ok(rows);
        }
    }
    Err(CmdError::new(
        "importNoSheet",
        "no hay ninguna hoja con la columna Host",
    ))
}

/// CSV sencillo con comillas dobles; el separador (`;` o `,`) se deduce de la primera línea.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or("");
    let sep = if first.matches(';').count() >= first.matches(',').count() && first.contains(';') {
        ';'
    } else {
        ','
    };
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell).trim().to_string()),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell).trim().to_string());
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell.trim().to_string());
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_detects_separator_and_quotes() {
        let rows = parse_csv(
            "Nombre;Host o IP;Notas\r\nr1;10.0.0.1;\"a; b\"\n;10.0.0.2;\"dice \"\"hola\"\"\"\n",
        );
        assert_eq!(rows[0], vec!["Nombre", "Host o IP", "Notas"]);
        assert_eq!(rows[1], vec!["r1", "10.0.0.1", "a; b"]);
        assert_eq!(rows[2], vec!["", "10.0.0.2", "dice \"hola\""]);
        let rows = parse_csv("Name,Host,Port\nx,1.1.1.1,22");
        assert_eq!(rows[1], vec!["x", "1.1.1.1", "22"]);
    }

    #[test]
    fn template_sheet_reads() {
        let dir = std::env::temp_dir().join(format!("termx-tpl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.xlsx");
        std::fs::write(&path, TEMPLATE).unwrap();
        let rows = read_rows(path.to_str().unwrap()).unwrap();
        assert!(
            rows[0].iter().any(|c| c.starts_with("Host")),
            "{:?}",
            rows[0]
        );
        assert!(rows.iter().any(|r| r.iter().any(|c| c == "10.10.0.3")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
