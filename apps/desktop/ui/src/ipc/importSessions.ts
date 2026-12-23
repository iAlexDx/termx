// Bindings de la importación de sesiones en lote (src-tauri/src/commands/import.rs).
import { invoke } from "@tauri-apps/api/core";
import type { Settings } from "./profiles";

export type ImportSource = "sshConfig" | "putty" | "mobaXterm" | "secureCrt";

/** Sesión leída de otro cliente (crate termx-import). */
export interface ClientSession {
  name: string;
  folder: string[];
  settings: Settings;
  /** Bastión: posición en la misma lista. */
  jump: number | null;
  notes: string;
  /** Lo que no se importa o conviene revisar; `code` se traduce con `import.warn.*`. */
  warnings: { code: string; detail: string }[];
  /** Bastión que el origen no guarda como sesión. */
  gateway: boolean;
}

export interface ClientImport {
  source: ImportSource;
  sessions: ClientSession[];
  /** Tipos que TermX no abre (RDP, VNC…). */
  skipped: { kind: string; count: number }[];
}

export type ImportRead = { kind: "table"; rows: string[][] } | ({ kind: "client" } & ClientImport);

export interface FoundClient {
  source: ImportSource;
  path: string;
  count: number;
}

export interface ImportItem {
  name: string;
  folder: string[];
  settings: Settings;
  notes: string;
  jumpItem?: number;
  updateId?: string;
}

export const sessionsTemplateSave = (dest: string) => invoke<void>("sessions_template_save", { dest });
/** Archivo o carpeta: hoja de cálculo / CSV, o sesiones de otro cliente. */
export const sessionsImportRead = (path: string) => invoke<ImportRead>("sessions_import_read", { path });
/** Clientes con sesiones guardadas en este equipo. */
export const sessionsImportDetect = () => invoke<FoundClient[]>("sessions_import_detect");
/** Todo o nada. Devuelve [creadas, actualizadas]. */
export const profilesImport = (base: string | null, items: ImportItem[]) =>
  invoke<[number, number]>("profiles_import", { base, items });
