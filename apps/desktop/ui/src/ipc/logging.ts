// Bindings de los logs de sesión (src-tauri/src/commands/logging.rs).
import { invoke } from "@tauri-apps/api/core";

export type LineEnding = "lf" | "crlf";
export type OnExists = "unique" | "append" | "overwrite";

/** Ajuste global (logging.json). Carpetas y sesiones cambian cada campo por separado. */
export interface LogConfig {
  enabled: boolean;
  /** "" = la carpeta de TermX. */
  dir: string;
  fileName: string;
  nameRegex: string;
  nameReplace: string;
  timestamps: boolean;
  timestampFormat: string;
  raw: boolean;
  notes: boolean;
  lineEnding: LineEnding;
  onExists: OnExists;
  /** 0 = sin límite. */
  maxSizeMb: number;
}

export const DEFAULT_LOG: LogConfig = {
  enabled: false,
  dir: "",
  fileName: "%n_%Y%m%d-%h%M%s.log",
  nameRegex: "",
  nameReplace: "",
  timestamps: true,
  timestampFormat: "[%Y-%m-%d %h:%M:%s.%l] ",
  raw: false,
  notes: true,
  lineEnding: "lf",
  onExists: "unique",
  maxSizeMb: 0,
};

export interface PreviewSample {
  session: string;
  host: string;
  user: string;
  port?: number | null;
  protocol: string;
  folders: string[];
}

export interface LogPreview {
  path: string;
  stamp: string;
}

/** Variables del nombre (las de Xshell y las propias de TermX). */
export const NAME_TOKENS = ["%n", "%H", "%u", "%p", "%P", "%f", "%Y", "%m", "%d", "%t", "%h", "%M", "%s"] as const;

export const loggingGet = () => invoke<LogConfig>("logging_get");
export const loggingSet = (config: LogConfig) => invoke<LogConfig>("logging_set", { config });
export const loggingPreview = (config: LogConfig, sample: PreviewSample) =>
  invoke<LogPreview>("logging_preview", { config, sample });
