// Bindings del historial de comandos (src-tauri/src/commands/history.rs, crate termx-history).
import { invoke } from "@tauri-apps/api/core";
import type { SessionId } from "./session";

export interface NewHistoryEntry {
  cmd: string;
  /** Identificador del equipo (host o puerto serie). */
  host: string;
  /** Nombre para mostrar (hostname del prompt). */
  label: string;
  vendor: string;
  /** Ejecutado en modo de configuración. */
  config: boolean;
}

export interface HistoryEntry extends NewHistoryEntry {
  count: number;
  last: number;
  /** Puede cortar servicio o borrar datos (reglas locales de termx-risk). */
  destructive: boolean;
}

export interface RemoteCommand {
  cmd: string;
  destructive: boolean;
}

/** Del más antiguo al más reciente. */
export const historyList = () => invoke<HistoryEntry[]>("history_list");
/** `null`: no se guarda (parece llevar un secreto). */
export const historyAdd = (entry: NewHistoryEntry) => invoke<HistoryEntry | null>("history_add", { entry });
export const historyRemove = (cmd: string) => invoke<void>("history_remove", { cmd });
export const historyClear = () => invoke<void>("history_clear");
/** Historial de bash/zsh del servidor, leído por SFTP (abre un canal si no lo hay). */
export const historyRemote = (id: SessionId) => invoke<RemoteCommand[]>("history_remote", { id });
