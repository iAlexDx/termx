// Bindings del resaltado en tiempo real (src-tauri/src/commands/highlight.rs).
import { invoke } from "@tauri-apps/api/core";

export const COLORS = [
  "red", "green", "yellow", "blue", "magenta", "cyan", "white", "gray",
  "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan",
] as const;
export type Color = (typeof COLORS)[number];

/** Tono aproximado del color ANSI en el tema de TermX (para las muestras de la UI). */
export const COLOR_CSS: Record<Color, string> = {
  red: "#cd3131", green: "#0dbc79", yellow: "#e5e510", blue: "#2472c8", magenta: "#bc3fbc",
  cyan: "#11a8cd", white: "#e5e5e5", gray: "#666666", brightRed: "#f14c4c", brightGreen: "#23d18b",
  brightYellow: "#f5f543", brightBlue: "#3b8eea", brightMagenta: "#d670d6", brightCyan: "#29b8db",
};

export interface Rule {
  id: string;
  name: string;
  pattern: string;
  color: Color;
  bold: boolean;
  ignoreCase: boolean;
  vendors: string[];
  builtin: boolean;
  enabled: boolean;
}

export interface HighlightState {
  enabled: boolean;
  rules: Rule[];
}

export interface RuleInput {
  name: string;
  pattern: string;
  color: Color;
  bold: boolean;
  ignoreCase: boolean;
  vendors: string[];
}

export const highlightGet = () => invoke<HighlightState>("highlight_get");
export const highlightSetEnabled = (enabled: boolean) => invoke<HighlightState>("highlight_set_enabled", { enabled });
export const highlightToggleRule = (id: string, enabled: boolean) =>
  invoke<HighlightState>("highlight_toggle_rule", { id, enabled });
export const highlightSaveRule = (id: string | null, rule: RuleInput) =>
  invoke<HighlightState>("highlight_save_rule", { id, rule });
export const highlightDeleteRule = (id: string) => invoke<HighlightState>("highlight_delete_rule", { id });
export const highlightCheckPattern = (pattern: string, ignoreCase: boolean) =>
  invoke<void>("highlight_check_pattern", { pattern, ignoreCase });
