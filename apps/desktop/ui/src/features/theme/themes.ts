// Temas de color de TermX. Cada tema da valores a los tokens `ink-*` y `brand-*` de Tailwind
// (variables CSS en <html>) y su paleta ANSI para xterm.js. Toda la UI usa esos tokens, así que
// cambiar de tema no necesita volver a montar nada.
import type { ITheme } from "@xterm/xterm";

export const THEME_IDS = ["violet", "ocean", "forest", "ember", "light", "mono"] as const;
export type ThemeId = (typeof THEME_IDS)[number];
export const DEFAULT_THEME: ThemeId = "violet";
const STORAGE_KEY = "termx.theme";

const STOPS = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950] as const;
type Scale = readonly [string, string, string, string, string, string, string, string, string, string, string];

export interface ThemeDef {
  light: boolean;
  ink: Scale;
  brand: Scale;
  /** Otros colores de Tailwind que hay que ajustar (p. ej. estados en el tema claro). */
  extra?: Record<string, string>;
  terminal: ITheme;
}

/** ANSI común de los temas oscuros: legible sobre cualquiera de sus fondos. */
const DARK_ANSI: ITheme = {
  black: "#1b1f2a",
  red: "#f2677b",
  green: "#4fd69c",
  yellow: "#f4c56a",
  blue: "#6ea8ff",
  magenta: "#b493ff",
  cyan: "#4fd1e0",
  white: "#c9d0dc",
  brightBlack: "#5b6479",
  brightRed: "#ff8a9a",
  brightGreen: "#7be8b6",
  brightYellow: "#ffd88f",
  brightBlue: "#93bfff",
  brightMagenta: "#cbb2ff",
  brightCyan: "#7fe3ee",
  brightWhite: "#f4f6fa",
};

function dark(ink: Scale, brand: Scale): ThemeDef {
  return {
    light: false,
    ink,
    brand,
    terminal: {
      ...DARK_ANSI,
      background: ink[10],
      foreground: "#d7dce6",
      cursor: brand[3],
      cursorAccent: ink[10],
      selectionBackground: `${brand[6]}59`,
    },
  };
}

export const THEMES: Record<ThemeId, ThemeDef> = {
  violet: dark(
    ["#f4f6fa", "#e6e9f0", "#cdd2dd", "#a9b1c1", "#8590a3", "#636d81", "#495165", "#333a4b", "#232836", "#161a24", "#0d1017"],
    ["#f0f0ff", "#e2e1ff", "#c9c7ff", "#a9a5ff", "#8b85ff", "#7065fb", "#5d50ef", "#4c3fd2", "#3c33a6", "#2d2878", "#1a1847"],
  ),
  ocean: dark(
    ["#f2f6fa", "#e2eaf3", "#c5d3e3", "#9fb3c9", "#7890ab", "#58708c", "#42566f", "#2f4057", "#1f2d40", "#13202f", "#0b1520"],
    ["#ecfeff", "#cffafe", "#a5f3fc", "#67e8f9", "#22d3ee", "#06b6d4", "#0891b2", "#0e7490", "#155e75", "#164e63", "#083344"],
  ),
  forest: dark(
    ["#f3f6f4", "#e4e9e6", "#c9d2cc", "#a3b0a8", "#7e8c84", "#5f6c65", "#48534d", "#343d38", "#232a26", "#161b18", "#0d110f"],
    ["#ecfdf5", "#d1fae5", "#a7f3d0", "#6ee7b7", "#34d399", "#10b981", "#059669", "#047857", "#065f46", "#064e3b", "#022c22"],
  ),
  ember: dark(
    ["#faf7f5", "#efe9e4", "#ddd3ca", "#c0b2a6", "#9c8c7f", "#786a5f", "#5b5048", "#423a34", "#2c2723", "#1c1916", "#120f0d"],
    ["#fff7ed", "#ffedd5", "#fed7aa", "#fdba74", "#fb923c", "#f97316", "#ea580c", "#c2410c", "#9a3412", "#7c2d12", "#431407"],
  ),
  // Claro: la escala ink va al revés (950 = fondo blanco, 50 = texto casi negro) para que las
  // mismas clases sirvan en los dos sentidos; los tonos claros de brand y de estado se oscurecen.
  light: {
    light: true,
    ink: ["#0f1219", "#1c2130", "#2e3546", "#454e62", "#5d677c", "#7a8396", "#9aa2b2", "#c3c9d4", "#dfe3ea", "#eef1f5", "#fbfcfd"],
    brand: ["#2d2878", "#3c33a6", "#4c3fd2", "#5246dc", "#5d50ef", "#7065fb", "#5d50ef", "#4c3fd2", "#c9c7ff", "#e2e1ff", "#f0f0ff"],
    extra: {
      "red-200": "#991b1b", "red-300": "#b91c1c", "red-400": "#dc2626", "red-950": "#fef2f2",
      "amber-300": "#b45309", "amber-400": "#d97706", "amber-950": "#fffbeb",
      "emerald-400": "#059669", "emerald-950": "#ecfdf5",
    },
    terminal: {
      background: "#fbfcfd",
      foreground: "#1c2130",
      cursor: "#5d50ef",
      cursorAccent: "#fbfcfd",
      selectionBackground: "#7065fb40",
      black: "#1c2130",
      red: "#c8243c",
      green: "#18864f",
      yellow: "#a76a00",
      blue: "#2563c9",
      magenta: "#7c3aed",
      cyan: "#0e7c8c",
      white: "#6b7385",
      brightBlack: "#7a8396",
      brightRed: "#e0384f",
      brightGreen: "#1f9d5e",
      brightYellow: "#b97800",
      brightBlue: "#3b7be0",
      brightMagenta: "#8b5cf6",
      brightCyan: "#138fa1",
      brightWhite: "#1c2130",
    },
  },
  // Blanco y negro: neutros puros (950 = negro) y brand en grises; 600 lo bastante oscuro para
  // que el texto blanco de los botones se lea. La terminal va en escala de grises; los puntos de
  // estado de la UI siguen en verde y rojo porque indican estado.
  mono: {
    light: false,
    ink: ["#ffffff", "#f0f0f0", "#d9d9d9", "#b3b3b3", "#8c8c8c", "#666666", "#4d4d4d", "#383838", "#262626", "#141414", "#000000"],
    brand: ["#ffffff", "#f5f5f5", "#e6e6e6", "#ffffff", "#d9d9d9", "#bfbfbf", "#4d4d4d", "#5c5c5c", "#333333", "#262626", "#1a1a1a"],
    terminal: {
      background: "#000000",
      foreground: "#e6e6e6",
      cursor: "#ffffff",
      cursorAccent: "#000000",
      selectionBackground: "#ffffff40",
      black: "#1a1a1a",
      red: "#ffffff",
      green: "#ffffff",
      yellow: "#cccccc",
      blue: "#d9d9d9",
      magenta: "#bfbfbf",
      cyan: "#bfbfbf",
      white: "#d9d9d9",
      brightBlack: "#8c8c8c",
      brightRed: "#ffffff",
      brightGreen: "#ffffff",
      brightYellow: "#e6e6e6",
      brightBlue: "#f0f0f0",
      brightMagenta: "#d9d9d9",
      brightCyan: "#d9d9d9",
      brightWhite: "#ffffff",
    },
  },
};

export function loadTheme(): ThemeId {
  const stored = localStorage.getItem(STORAGE_KEY);
  return (THEME_IDS as readonly string[]).includes(stored ?? "") ? (stored as ThemeId) : DEFAULT_THEME;
}

export function saveTheme(id: ThemeId) {
  localStorage.setItem(STORAGE_KEY, id);
}

/** Pone las variables del tema en <html>. Las variables extra del tema anterior se quitan. */
export function applyTheme(id: ThemeId) {
  const def = THEMES[id];
  const root = document.documentElement;
  for (const t of Object.values(THEMES)) for (const k of Object.keys(t.extra ?? {})) root.style.removeProperty(`--color-${k}`);
  STOPS.forEach((stop, i) => {
    root.style.setProperty(`--color-ink-${stop}`, def.ink[i]);
    root.style.setProperty(`--color-brand-${stop}`, def.brand[i]);
  });
  for (const [k, v] of Object.entries(def.extra ?? {})) root.style.setProperty(`--color-${k}`, v);
  root.style.colorScheme = def.light ? "light" : "dark";
  root.dataset.theme = id;
}
