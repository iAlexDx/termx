// Bindings de la IA local opcional (src-tauri/src/commands/ai.rs).
// Este archivo solo declara funciones: no hace nada hasta que alguien las llama.
import { invoke } from "@tauri-apps/api/core";
import type { CmdError } from "./error";
import type { SessionId } from "./session";
import type { Lang } from "../i18n";

export type ProviderKind = "builtin" | "ollama" | "lm_studio" | "llama_cpp";
export type Risk = "low" | "config" | "destructive";

export const DEFAULT_URLS: Record<ProviderKind, string> = {
  builtin: "",
  ollama: "http://localhost:11434",
  lm_studio: "http://localhost:1234",
  llama_cpp: "http://localhost:8080",
};

export interface AiSettings {
  enabled: boolean;
  provider: ProviderKind;
  baseUrl: string;
  model: string | null;
  contextLines: number;
}

export interface AiStatus {
  /** `false` = TermX compilado sin IA. */
  available: boolean;
  enabled: boolean;
  starting: boolean;
  settings: AiSettings | null;
  model: string | null;
  models: string[];
  error: CmdError | null;
}

export interface ProviderInfo {
  kind: ProviderKind;
  base_url: string;
  models: string[];
}

export type CopilotTask = { type: "translate"; request: string } | { type: "explain_error" };

export interface CopilotAnswer {
  commands: { text: string; risk: Risk }[];
  explanation: string;
  risk: Risk;
  model: string | null;
  context: { vendor: string; os: string; mode: string; hostname: string | null; lines: number };
}

export const aiStatus = () => invoke<AiStatus>("ai_status");
export const aiDetect = () => invoke<ProviderInfo[]>("ai_detect");
export const aiEnable = (settings: AiSettings) => invoke<AiStatus>("ai_enable", { settings });
export const aiDisable = () => invoke<AiStatus>("ai_disable");
export const aiSuggest = (id: SessionId, task: CopilotTask, lang: Lang) =>
  invoke<CopilotAnswer>("ai_suggest", { id, task, lang });
/** Escribe el comando en la línea sin Enter (Rust quita saltos de línea y controles). */
export const aiInsert = (id: SessionId, text: string) => invoke<void>("ai_insert", { id, text });

// ── Motor integrado (llama-server incluido en TermX) ─────────────────────────────────
export interface CatalogEntry {
  id: string;
  name: string;
  file: string;
  size: number;
  license: string;
  ramGb: number;
  recommended: boolean;
  installed: boolean;
}

export interface DownloadProgress {
  id: string;
  done: number;
  total: number;
  state: "running" | "done" | "cancelled" | "error";
  error: CmdError | null;
}

export interface EngineInfo {
  /** `true` = esta instalación trae llama-server. */
  bundled: boolean;
  catalog: CatalogEntry[];
  installed: { file: string; size: number }[];
  download: DownloadProgress | null;
  modelsDir: string;
}

/** `null` = TermX compilado sin IA. */
export const aiEngine = () => invoke<EngineInfo | null>("ai_engine");
export const aiModelDownload = (id: string) => invoke<void>("ai_model_download", { id });
export const aiModelCancel = () => invoke<void>("ai_model_cancel");
export const aiModelDelete = (file: string) => invoke<EngineInfo>("ai_model_delete", { file });
export const aiModelImport = (path: string) => invoke<EngineInfo>("ai_model_import", { path });
