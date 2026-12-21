// Bindings de los scripts (src-tauri/src/commands/scripts.rs).
import { Channel, invoke } from "@tauri-apps/api/core";
import type { SessionId } from "./session";

export type ScriptLanguage = "lua" | "python";

export interface ScriptFile {
  name: string;
  language: ScriptLanguage;
  size: number;
}

export type ScriptEvent =
  | { type: "log"; text: string }
  | { type: "sent"; text: string }
  | { type: "stderr"; text: string }
  | { type: "finished"; ok: boolean; cancelled: boolean; error: string | null; elapsedMs: number };

export const scriptsList = () => invoke<ScriptFile[]>("scripts_list");
export const scriptRead = (name: string) => invoke<string>("script_read", { name });
export const scriptSave = (name: string, content: string) => invoke<ScriptFile[]>("script_save", { name, content });
export const scriptDelete = (name: string) => invoke<ScriptFile[]>("script_delete", { name });
export const scriptsPython = () => invoke<string | null>("scripts_python");
export const scriptCancel = (run: number) => invoke<void>("script_cancel", { run });

export function scriptRun(id: SessionId, name: string, language: ScriptLanguage, source: string,
  onEvent: (e: ScriptEvent) => void): Promise<number> {
  const ch = new Channel<ScriptEvent>();
  ch.onmessage = onEvent;
  return invoke<number>("script_run", { id, name, language, source, onEvent: ch });
}

export const languageOf = (name: string): ScriptLanguage | null =>
  name.toLowerCase().endsWith(".lua") ? "lua" : name.toLowerCase().endsWith(".py") ? "python" : null;

/** Importa archivos .lua/.py; devuelve los nombres con que quedaron (renombrados si ya existían). */
export const scriptsImport = (paths: string[]) => invoke<string[]>("scripts_import", { paths });
export const scriptExport = (name: string, dest: string) => invoke<void>("script_export", { name, dest });
