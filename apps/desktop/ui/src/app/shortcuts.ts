export type Shortcut =
  | "palette" | "newTab" | "closePane" | "splitRight" | "splitDown" | "nextTab" | "prevTab" | "reconnect" | "multiExec" | "copilot";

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
  if (!mod) return null;
  switch (k) {
    case "t": return "newTab";
    case "w": return "closePane";
    case "d": return "splitRight";
    case "e": return "splitDown";
    case "r": return "reconnect";
    case "b": return "multiExec";
    case "g": return "copilot";
    default: return null;
  }
}

export const shortcutHint = (s: Shortcut) => {
  const m = isMac ? "⌘" : "Ctrl+Shift+";
  return { palette: `${m}K`, newTab: `${m}T`, closePane: `${m}W`, splitRight: `${m}D`, splitDown: `${m}E`, nextTab: "Ctrl+Tab", prevTab: "Ctrl+Shift+Tab", reconnect: `${m}R`, multiExec: `${m}B`, copilot: `${m}G` }[s];
};
