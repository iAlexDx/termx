// Ajustes de la pestaña nueva (solo de la UI, como el tema y el idioma): qué se abre con
// el botón +, qué shell usa la terminal local y si TermX intercepta ssh/telnet/serial ahí.
import { useCallback, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";

export type NewTabMode = "form" | "command" | "local";
export const NEW_TAB_MODES: NewTabMode[] = ["form", "command", "local"];

export interface NewTabSettings {
  mode: NewTabMode;
  /** Id de `local_shells`; vacío = la predeterminada del equipo. */
  localShell: string;
  intercept: boolean;
  preview: boolean;
}

const KEY = "termx.newTab";
const RECENT_KEY = "termx.recentCommands";
const MAX_RECENT = 10;
// Decisión de producto: el + abre la terminal local (PowerShell en Windows); "Conectar" abre
// el formulario "Nueva conexión".
const DEFAULTS: NewTabSettings = { mode: "local", localShell: "", intercept: true, preview: true };

function load(): NewTabSettings {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "null") as Partial<NewTabSettings> | null;
    const s = { ...DEFAULTS, ...(raw ?? {}) };
    if (!NEW_TAB_MODES.includes(s.mode)) s.mode = DEFAULTS.mode;
    return s;
  } catch {
    return DEFAULTS;
  }
}

let current = load();
const listeners = new Set<() => void>();
const subscribe = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };

export function getNewTabSettings(): NewTabSettings {
  return current;
}

export function useNewTabSettings(): [NewTabSettings, (patch: Partial<NewTabSettings>) => void] {
  const s = useSyncExternalStore(subscribe, () => current);
  const set = useCallback((patch: Partial<NewTabSettings>) => {
    current = { ...current, ...patch };
    localStorage.setItem(KEY, JSON.stringify(current));
    listeners.forEach((f) => f());
  }, []);
  return [s, set];
}

/** Comandos escritos con éxito, el último primero (nunca llevan contraseña). */
export function recentCommands(): string[] {
  try {
    const list = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

export function rememberCommand(cmd: string) {
  const c = cmd.trim();
  if (!c) return;
  const list = [c, ...recentCommands().filter((x) => x !== c)].slice(0, MAX_RECENT);
  localStorage.setItem(RECENT_KEY, JSON.stringify(list));
}

export interface ShellInfo {
  id: string;
  name: string;
  program: string;
  args: string[];
}

let shellsCache: Promise<ShellInfo[]> | null = null;
/** Shells instaladas (la predeterminada primero). Se consulta una vez. */
export function localShells(): Promise<ShellInfo[]> {
  shellsCache ??= invoke<ShellInfo[]>("local_shells").catch(() => {
    shellsCache = null;
    return [];
  });
  return shellsCache;
}
