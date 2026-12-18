import { Check } from "lucide-react";
import { useT } from "../../i18n";
import { useTheme } from "./ThemeProvider";
import { THEME_IDS, THEMES } from "./themes";

/** Selector de tema que se abre sobre la barra de estado. */
export function ThemeMenu({ onClose }: { onClose: () => void }) {
  const t = useT();
  const { theme, setTheme } = useTheme();
  return (
    <div className="fixed inset-0 z-50" onMouseDown={onClose}>
      <div role="menu" aria-label={t("theme.title")} data-testid="theme-menu"
        className="absolute bottom-9 right-24 w-56 rounded-lg border border-ink-700/80 bg-ink-800/95 p-1 text-sm shadow-xl shadow-black/40 backdrop-blur"
        onMouseDown={(e) => e.stopPropagation()}>
        <div className="px-2.5 pb-1 pt-1.5 text-[11px] font-semibold uppercase tracking-wider text-ink-500">{t("theme.title")}</div>
        {THEME_IDS.map((id) => {
          const d = THEMES[id];
          return (
            <button key={id} role="menuitemradio" aria-checked={theme === id} data-theme-id={id}
              onClick={() => { setTheme(id); onClose(); }}
              className="flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-ink-200 transition-colors hover:bg-ink-700/70 hover:text-ink-50">
              <span className="flex h-5 w-8 shrink-0 items-center justify-end overflow-hidden rounded border border-black/20 pr-1"
                style={{ background: `linear-gradient(90deg, ${d.ink[9]} 0 55%, ${d.ink[10]} 55%)` }}>
                <span className="h-2.5 w-2.5 rounded-full" style={{ background: d.brand[5] }} />
              </span>
              <span className="flex-1">{t(`theme.${id}`)}</span>
              {theme === id && <Check size={14} aria-hidden className="text-brand-400" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}
