// Sugerencias sobre la terminal: texto gris tras el cursor y lista debajo (o encima si no cabe).
import { File, Folder, History, Network, TriangleAlert } from "lucide-react";
import { useT } from "../../i18n";
import type { CompletionView } from "./controller";
import type { SuggestionKind } from "./engine";

const ICONS: Record<SuggestionKind, typeof File> = { host: History, vendor: Network, dir: Folder, file: File };
const ROW = 24;
const FOOTER = 25;

interface Props {
  view: CompletionView;
  /** Rejilla de xterm.js dentro del panel, en píxeles. */
  grid: { left: number; top: number; cell: number; line: number; cols: number; width: number; height: number };
  font: { family: string; size: number };
  onChoose: (index: number) => void;
}

export function CompletionOverlay({ view, grid, font, onChoose }: Props) {
  const t = useT();
  const x = grid.left + view.col * grid.cell;
  const y = grid.top + view.row * grid.line;
  const height = view.items.length * ROW + FOOTER + 10;
  const below = y + grid.line + height <= grid.height || y < height;
  const chosen = view.items[view.selected]?.kind;
  const keys = !chosen ? (view.ghost ? "completion.keys" : "completion.keysList")
    : chosen === "host" || chosen === "vendor" ? "completion.keysCommand" : "completion.keysPath";
  const width = Math.min(460, grid.width - 16);
  return (
    <>
      <div aria-hidden data-testid="completion-ghost" className="pointer-events-none absolute z-10 flex overflow-hidden whitespace-pre text-ink-500"
        style={{ left: x, top: y, height: grid.line, lineHeight: `${grid.line}px`, fontFamily: font.family, fontSize: font.size, maxWidth: Math.max(0, grid.cols - view.col) * grid.cell }}>
        {/* Una celda por carácter: el ancho de xterm.js se redondea y el texto se correría. */}
        {[...view.ghost].slice(0, grid.cols).map((c, i) => <span key={i} className="shrink-0" style={{ width: grid.cell }}>{c}</span>)}
      </div>
      <div role="listbox" aria-label={t("completion.title")} data-testid="completion"
        className="absolute z-20 overflow-hidden rounded-md border border-ink-700 bg-ink-900/95 py-1 text-xs shadow-xl shadow-black/50"
        style={{ width, left: Math.max(8, Math.min(x, grid.width - width - 8)), ...(below ? { top: y + grid.line + 4 } : { top: y - height - 4 }) }}>
        {view.items.map((s, i) => {
          const Icon = ICONS[s.kind];
          const on = i === view.selected;
          return (
            <div key={`${s.kind}${s.text}`} role="option" aria-selected={on} data-kind={s.kind}
              // mousedown: el foco no sale de la terminal.
              onMouseDown={(e) => { e.preventDefault(); e.stopPropagation(); if (e.button === 0) onChoose(i); }}
              className={`flex cursor-pointer items-center gap-2 px-2.5 ${on ? "bg-brand-600 text-white" : "text-ink-200 hover:bg-ink-800"}`} style={{ height: ROW }}>
              <Icon size={13} aria-hidden className={`shrink-0 ${on ? "text-white" : "text-ink-500"}`} />
              <span className="min-w-0 flex-1 truncate font-mono">{s.text}</span>
              {s.destructive && (
                <span title={t("completion.destructive")} className={`flex shrink-0 items-center gap-1 ${on ? "text-white" : "text-amber-400"}`}>
                  <TriangleAlert size={12} aria-label={t("completion.destructive")} />
                </span>
              )}
              {s.from && <span className={`max-w-32 shrink-0 truncate text-[11px] ${on ? "text-white/80" : "text-ink-500"}`}>{s.from}</span>}
            </div>
          );
        })}
        <div className="mt-1 truncate border-t border-ink-800 px-2.5 pt-1 text-[11px] text-ink-500">
          {t(keys)}
        </div>
      </div>
    </>
  );
}
