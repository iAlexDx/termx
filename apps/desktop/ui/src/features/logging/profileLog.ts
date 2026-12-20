// Traducción entre los campos `log*` de un perfil y el ajuste de log, y herencia
// carpeta → sesión sobre el ajuste global.
import type { LogConfig } from "../../ipc/logging";
import type { ProfileNode, Settings } from "../../ipc/profiles";
import { ancestors } from "../profiles/tree";
import type { LogInherit } from "./LogFields";

export function settingsToLog(s: Settings): Partial<LogConfig> {
  return {
    enabled: s.logging,
    dir: s.logDir,
    fileName: s.logFileName,
    nameRegex: s.logNameRewrite?.pattern,
    nameReplace: s.logNameRewrite?.replace,
    timestamps: s.logTimestamps,
    timestampFormat: s.logTimestampFormat,
    raw: s.logRaw,
    notes: s.logNotes,
    lineEnding: s.logLineEnding,
    onExists: s.logOnExists,
    maxSizeMb: s.logMaxSizeMb,
  };
}

const blank = (v: string | undefined) => (v === undefined || v.trim() === "" ? undefined : v);

export function logToSettings(l: Partial<LogConfig>): Partial<Settings> {
  return {
    logging: l.enabled,
    logDir: blank(l.dir),
    logFileName: blank(l.fileName),
    logNameRewrite: l.nameRegex === undefined ? undefined : { pattern: l.nameRegex, replace: l.nameReplace ?? "" },
    logTimestamps: l.timestamps,
    logTimestampFormat: l.timestampFormat === "" ? undefined : l.timestampFormat,
    logRaw: l.raw,
    logNotes: l.notes,
    logLineEnding: l.lineEnding,
    logOnExists: l.onExists,
    logMaxSizeMb: l.maxSizeMb,
  };
}

/** Lo que heredaría un nodo hijo de `parent`: global y encima cada carpeta, la más cercana gana. */
export function logInherit(global: LogConfig, nodes: ProfileNode[], parent: string | null): LogInherit {
  const values = { ...global };
  const from: LogInherit["from"] = {};
  const chain = ancestors(nodes, parent).reverse(); // raíz → padre
  for (const a of chain) {
    for (const [k, v] of Object.entries(settingsToLog(a.settings)) as [keyof LogConfig, unknown][]) {
      if (v === undefined || ((k === "dir" || k === "fileName" || k === "timestampFormat") && v === "")) continue;
      (values as Record<string, unknown>)[k] = v;
      from[k] = a.name;
      if (k === "nameRegex") from.nameReplace = a.name;
    }
  }
  return { values, from };
}

/** Hay algo de log fijado en este nodo (para abrir la sección del editor). */
export const hasOwnLog = (s: Settings) => Object.values(settingsToLog(s)).some((v) => v !== undefined);
