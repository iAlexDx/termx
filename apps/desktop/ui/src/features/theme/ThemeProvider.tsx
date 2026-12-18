import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import { applyTheme, loadTheme, saveTheme, THEMES, type ThemeDef, type ThemeId } from "./themes";

interface ThemeCtx {
  theme: ThemeId;
  def: ThemeDef;
  setTheme: (id: ThemeId) => void;
}

const Ctx = createContext<ThemeCtx | null>(null);

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [theme, setState] = useState<ThemeId>(loadTheme);
  const setTheme = useCallback((id: ThemeId) => {
    applyTheme(id);
    saveTheme(id);
    setState(id);
  }, []);
  const value = useMemo(() => ({ theme, def: THEMES[theme], setTheme }), [theme, setTheme]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useTheme(): ThemeCtx {
  const c = useContext(Ctx);
  if (!c) throw new Error("ThemeProvider ausente");
  return c;
}
