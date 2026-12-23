// Ajustes de la ventana y la terminal (solo de la UI, como el tema y el idioma). Se guardan
// en localStorage y se aplican en caliente: las terminales abiertas leen el cambio al momento.
import { useCallback, useSyncExternalStore } from "react";

export type CursorStyle = "block" | "bar" | "underline";
export const CURSOR_STYLES: CursorStyle[] = ["block", "bar", "underline"];

export interface UiSettings {
  /** Terminal */
  fontSize: number;
  cursorStyle: CursorStyle;
  cursorBlink: boolean;
  scrollback: number;
  copyOnSelect: boolean;
  rightClickPaste: boolean;
  /** Pedir confirmación (mostrando el texto) antes de pegar varias líneas o mucho texto. */
  pasteConfirm: boolean;
  /** Desde cuántas líneas se pide confirmación (también con más de PASTE_CONFIRM_CHARS caracteres). */
  pasteConfirmLines: number;
  /** Sugerencias al escribir (historial de comandos). */
  completion: boolean;
  /** Rutas e historial de la shell, por SFTP y solo en servidores Linux (y rutas en la terminal local). */
  completionPaths: boolean;
  /** Conexión: si la sesión no tiene nombre propio, se usa el hostname del prompt. */
  autoName: boolean;
  /** Apariencia */
  showHost: boolean;
  showLegend: boolean;
  /** Barra lateral (se recuerda entre arranques). */
  sidebarOpen: boolean;
  sidebarWidth: number;
  /** Alto del panel SFTP/Scripts bajo la terminal. */
  dockHeight: number;
}

const KEY = "termx.ui";
export const UI_DEFAULTS: UiSettings = {
  fontSize: 14,
  cursorStyle: "bar",
  cursorBlink: true,
  scrollback: 10_000,
  copyOnSelect: false,
  rightClickPaste: true,
  pasteConfirm: true,
  pasteConfirmLines: 2,
  completion: true,
  completionPaths: true,
  autoName: true,
  showHost: false,
  showLegend: true,
  sidebarOpen: true,
  sidebarWidth: 272,
  dockHeight: 250,
};

/** Lo que se considera "mucho" al pegar: más de una línea o más de estos caracteres. */
export const PASTE_CONFIRM_CHARS = 200;
export const PASTE_LINES = { min: 2, max: 100 };
/** Líneas que se pegarían (un salto de línea final no cuenta como línea más). */
export const pasteLines = (text: string) => text.replace(/(\r\n|\r|\n)$/, "").split(/\r\n|\r|\n/).length;
export const pasteNeedsConfirm = (text: string, minLines = 2) => pasteLines(text) >= minLines || text.length > PASTE_CONFIRM_CHARS;

export const FONT_SIZE = { min: 10, max: 22 };
export const SCROLLBACK = { min: 1_000, max: 200_000 };
export const SIDEBAR = { min: 200, max: 560 };
/** El máximo real del panel inferior depende de la ventana: alto - 260 px (ver dockMax). */
export const DOCK = { min: 120, max: 2000 };
export const dockMax = (windowHeight: number) => Math.max(DOCK.min, windowHeight - 260);

const clamp = (v: unknown, lo: number, hi: number, def: number) =>
  typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, Math.round(v))) : def;

/** Valores leídos de disco: lo que falte o no valga vuelve al de fábrica. */
export function sanitize(raw: Partial<UiSettings> | null): UiSettings {
  const s = { ...UI_DEFAULTS, ...(raw ?? {}) };
  s.fontSize = clamp(s.fontSize, FONT_SIZE.min, FONT_SIZE.max, UI_DEFAULTS.fontSize);
  s.pasteConfirmLines = clamp(s.pasteConfirmLines, PASTE_LINES.min, PASTE_LINES.max, UI_DEFAULTS.pasteConfirmLines);
  s.scrollback = clamp(s.scrollback, SCROLLBACK.min, SCROLLBACK.max, UI_DEFAULTS.scrollback);
  s.sidebarWidth = clamp(s.sidebarWidth, SIDEBAR.min, SIDEBAR.max, UI_DEFAULTS.sidebarWidth);
  s.dockHeight = clamp(s.dockHeight, DOCK.min, DOCK.max, UI_DEFAULTS.dockHeight);
  if (!CURSOR_STYLES.includes(s.cursorStyle)) s.cursorStyle = UI_DEFAULTS.cursorStyle;
  for (const k of ["cursorBlink", "copyOnSelect", "rightClickPaste", "pasteConfirm", "completion", "completionPaths", "autoName", "showHost", "showLegend", "sidebarOpen"] as const) {
    if (typeof s[k] !== "boolean") s[k] = UI_DEFAULTS[k];
  }
  return s;
}

function load(): UiSettings {
  try {
    return sanitize(JSON.parse(localStorage.getItem(KEY) ?? "null"));
  } catch {
    return UI_DEFAULTS;
  }
}

let current = load();
const listeners = new Set<() => void>();
const subscribe = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };

export function getUiSettings(): UiSettings {
  return current;
}

export function setUiSettings(patch: Partial<UiSettings>) {
  current = sanitize({ ...current, ...patch });
  localStorage.setItem(KEY, JSON.stringify(current));
  listeners.forEach((f) => f());
}

export function useUiSettings(): [UiSettings, (patch: Partial<UiSettings>) => void] {
  const s = useSyncExternalStore(subscribe, () => current);
  const set = useCallback((patch: Partial<UiSettings>) => setUiSettings(patch), []);
  return [s, set];
}
