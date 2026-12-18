// i18n mínimo y tipado: sin dependencias, claves comprobadas por TypeScript.
// Idioma: el elegido por el usuario (localStorage) o, la primera vez, el del sistema.
import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import en from "./en";
import es, { type Messages } from "./es";

export const LANGUAGES = { es: "Español", en: "English" } as const;
export type Lang = keyof typeof LANGUAGES;
const DICTS: Record<Lang, Messages> = { es, en };
const STORAGE_KEY = "termx.lang";

type Leaves<T, P extends string = ""> = {
  [K in keyof T & string]: T[K] extends string ? `${P}${K}` : Leaves<T[K], `${P}${K}.`>;
}[keyof T & string];
export type MessageKey = Leaves<Messages>;
export type Translate = (key: MessageKey, vars?: Record<string, string | number>) => string;

export function detectLang(stored: string | null, browser: readonly string[]): Lang {
  if (stored && stored in LANGUAGES) return stored as Lang;
  for (const tag of browser) {
    const base = tag.toLowerCase().split("-")[0];
    if (base in LANGUAGES) return base as Lang;
  }
  return "en";
}

export function translate(lang: Lang, key: MessageKey, vars?: Record<string, string | number>): string {
  let node: unknown = DICTS[lang];
  for (const part of key.split(".")) node = (node as Record<string, unknown>)?.[part];
  let text = typeof node === "string" ? node : key;
  if (vars) for (const [k, v] of Object.entries(vars)) text = text.split(`{${k}}`).join(String(v));
  return text;
}

interface I18n {
  lang: Lang;
  setLang: (l: Lang) => void;
  t: Translate;
}

const Ctx = createContext<I18n | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [lang, setLangState] = useState<Lang>(() =>
    detectLang(localStorage.getItem(STORAGE_KEY), navigator.languages ?? [navigator.language]),
  );
  const setLang = useCallback((l: Lang) => {
    localStorage.setItem(STORAGE_KEY, l);
    setLangState(l);
  }, []);
  useEffect(() => { document.documentElement.lang = lang; }, [lang]);
  const value = useMemo<I18n>(() => ({ lang, setLang, t: (k, v) => translate(lang, k, v) }), [lang, setLang]);
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useI18n(): I18n {
  const c = useContext(Ctx);
  if (!c) throw new Error("I18nProvider ausente");
  return c;
}

export const useT = () => useI18n().t;
