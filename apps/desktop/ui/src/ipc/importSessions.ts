// Bindings de la importación de sesiones en lote (src-tauri/src/commands/import.rs).
import { invoke } from "@tauri-apps/api/core";

export const sessionsTemplateSave = (dest: string) => invoke<void>("sessions_template_save", { dest });
/** Filas de texto del archivo (cabecera incluida). */
export const sessionsImportRead = (path: string) => invoke<string[][]>("sessions_import_read", { path });
