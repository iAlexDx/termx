// Bindings del actualizador (src-tauri/src/commands/updates.rs).
import { Channel, invoke } from "@tauri-apps/api/core";

export interface UpdateStatus {
  configured: boolean;
  /** La edición (Lite portable) no tiene actualizaciones automáticas. */
  notInEdition: boolean;
  currentVersion: string;
  checkOnStart: boolean;
  endpoint: string;
}

export interface UpdateInfo {
  version: string;
  currentVersion: string;
  date: number | null;
  notes: string | null;
}

/** ¿La licencia cubre una versión publicada en `date`? Igual que `License::covers_release` en Rust:
 * «actualizaciones hasta» incluye todo ese día (UTC). */
export const coveredBy = (updatesUntil: number | null | undefined, date: number | null) =>
  !updatesUntil || !date || date < updatesUntil + 86_400;

export type InstallEvent =
  | { type: "progress"; downloaded: number; total: number | null }
  | { type: "installing" };

export const updateStatus = () => invoke<UpdateStatus>("update_status");
export const updateSetAuto = (checkOnStart: boolean) => invoke<void>("update_set_auto", { checkOnStart });
export const updateCheck = () => invoke<UpdateInfo | null>("update_check");
export const appRelaunch = () => invoke<void>("app_relaunch");

export function updateInstall(onEvent: (e: InstallEvent) => void): Promise<void> {
  const ch = new Channel<InstallEvent>();
  ch.onmessage = onEvent;
  return invoke<void>("update_install", { onEvent: ch });
}
