//! Puertos serie del sistema, para el selector de la conexión rápida y del editor.

use termx_serial::PortInfo;

use super::blocking;
use super::error::CmdError;

/// La enumeración toca el sistema (sysfs, registro de Windows, IOKit): fuera del runtime.
#[tauri::command]
pub async fn serial_ports() -> Result<Vec<PortInfo>, CmdError> {
    crate::edition::require(crate::edition::Capability::Serial)?;
    blocking(termx_serial::list_ports).await
}
