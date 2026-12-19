// Edición de esta compilación (src-tauri/src/edition.rs): Full o Lite, funciones que deja
// fuera (editions.json) y si guarda los datos en modo portable.
import { invoke } from "@tauri-apps/api/core";

export type Edition = "full" | "lite";
export type Capability = "ai" | "multiExec" | "scripting" | "sftp" | "tunnels" | "serial" | "telnet" | "updater";

export interface EditionInfo {
  edition: Edition;
  disabled: Capability[];
  /** Carpeta de datos en uso. */
  dir: string;
  portable: boolean;
  /** Se pidió portable pero la carpeta no era escribible: se usa la del sistema. */
  portableError: string | null;
}

let current: EditionInfo | null = null;

/** Se llama una vez antes de pintar la app (main.tsx): después, `hasCap` es síncrono. */
export async function loadEdition(): Promise<EditionInfo | null> {
  current = await invoke<EditionInfo>("app_edition").catch(() => null);
  return current;
}

export const edition = () => current;

/** ¿Esta edición incluye la función? Sin información (p. ej. vite sin Tauri), todo. */
export const hasCap = (c: Capability) => !current?.disabled.includes(c);
