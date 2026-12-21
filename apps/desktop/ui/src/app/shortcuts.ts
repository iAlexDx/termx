export type Shortcut =
  | "palette" | "newTab" | "closePane" | "splitRight" | "splitDown" | "nextTab" | "prevTab" | "reconnect" | "multiExec" | "copilot"
  | "finder" | "settings" | "log" | "scripts" | "sftp";

const isMac = typeof navigator !== "undefined" && /Mac/.test(navigator.platform);

/**
 * Atajos globales. Dentro del terminal solo cuentan combinaciones que ningún equipo usa
 * (Ctrl+Shift+…): Ctrl+K a secas es "borrar hasta fin de línea" en bash e IOS, así que
 * en el terminal la paleta es Ctrl+Shift+K (Cmd+K en macOS).
 */
export function matchShortcut(e: KeyboardEvent, inTerminal: boolean): Shortcut | null {
  const k = e.key.toLowerCase();
  const mod = isMac ? e.metaKey : e.ctrlKey && e.shiftKey;
  if (k === "k" && (mod || (isMac && e.metaKey) || (!inTerminal && e.ctrlKey))) return "palette";
  if (e.ctrlKey && k === "tab") return e.shiftKey ? "prevTab" : "nextTab";
  // Ctrl+, no lo usa ningún equipo; Ctrl+F sí (avanzar un carácter): en el terminal, Ctrl+Shift+F.
  if ((isMac ? e.metaKey : e.ctrlKey) && !e.shiftKey && k === ",") return "settings";
  if (k === "f" && !inTerminal && (isMac ? e.metaKey : e.ctrlKey) && !e.altKey) return "finder";
  if (!mod) return null;
  switch (k) {
    case "t": return "newTab";
    case "w": return "closePane";
    case "d": return "splitRight";
    case "e": return "splitDown";
    case "r": return "reconnect";
    case "b": return "multiExec";
    case "g": return "copilot";
    case "f": return "finder";
    case "l": return "log";
    case "y": return "scripts";
    case "s": return "sftp";
    default: return null;
  }
}

export const shortcutHint = (s: Shortcut) => {
  const m = isMac ? "⌘" : "Ctrl+Shift+";
  const c = isMac ? "⌘" : "Ctrl+";
  return {
    palette: `${m}K`, newTab: `${m}T`, closePane: `${m}W`, splitRight: `${m}D`, splitDown: `${m}E`, nextTab: "Ctrl+Tab",
    prevTab: "Ctrl+Shift+Tab", reconnect: `${m}R`, multiExec: `${m}B`, copilot: `${m}G`, finder: `${c}F`, settings: `${c},`, log: `${m}L`, scripts: `${m}Y`, sftp: `${m}S`,
  }[s];
};

/** Lista de Ajustes › Teclado (clave de i18n de la acción + teclas). */
export const SHORTCUT_LIST: { label: string; keys: string }[] = [
  { label: "shortcuts.finder", keys: `${shortcutHint("finder")} · ${isMac ? "⌘F" : "Ctrl+Shift+F"}` },
  { label: "shortcuts.palette", keys: shortcutHint("palette") },
  { label: "shortcuts.newTab", keys: shortcutHint("newTab") },
  { label: "shortcuts.closePane", keys: shortcutHint("closePane") },
  { label: "shortcuts.nextTab", keys: `${shortcutHint("nextTab")} · ${shortcutHint("prevTab")}` },
  { label: "shortcuts.splitRight", keys: shortcutHint("splitRight") },
  { label: "shortcuts.splitDown", keys: shortcutHint("splitDown") },
  { label: "shortcuts.reconnect", keys: shortcutHint("reconnect") },
  { label: "shortcuts.multiExec", keys: shortcutHint("multiExec") },
  { label: "shortcuts.log", keys: shortcutHint("log") },
  { label: "shortcuts.sftp", keys: shortcutHint("sftp") },
  { label: "shortcuts.scripts", keys: shortcutHint("scripts") },
  { label: "shortcuts.copilot", keys: shortcutHint("copilot") },
  { label: "shortcuts.settings", keys: shortcutHint("settings") },
];
