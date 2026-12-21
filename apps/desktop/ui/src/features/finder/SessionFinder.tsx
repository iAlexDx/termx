// Buscador de sesiones guardadas (Ctrl+F): ventana flotante que busca por nombre, IP,
// fabricante o carpeta. ↑↓ para moverse, Enter conecta, Ctrl+Enter la abre detrás, Esc cierra.
import { useEffect, useMemo, useRef, useState } from "react";
import { Search } from "lucide-react";
import type { ProfileNode } from "../../ipc/profiles";
import { useT } from "../../i18n";
import { VENDOR_BADGES, VENDOR_NAMES } from "../../app/vendors";
import { ancestors } from "../profiles/tree";
import { StatusDot, type SessionStatus } from "../profiles/SessionTree";

interface Props {
  nodes: ProfileNode[];
  status: Record<string, SessionStatus>;
  vendors: Record<string, string>;
  /** Texto inicial (lo escrito en la barra de conexión rápida que no era un comando). */
  initial?: string;
  onOpen: (id: string, background: boolean) => void;
  onClose: () => void;
}

interface Item {
  node: ProfileNode;
  host: string;
  folder: string;
  vendor?: string;
  score: number;
}

const MAX = 50;

/** Puntuación sencilla: empieza por > contiene, y el nombre pesa más que la IP o la carpeta. */
export function score(q: string, fields: [string, number][]): number {
  let best = 0;
  for (const [text, weight] of fields) {
    const v = text.toLowerCase();
    if (!v) continue;
    if (v === q) best = Math.max(best, 4 * weight);
    else if (v.startsWith(q)) best = Math.max(best, 3 * weight);
    else if (v.includes(q)) best = Math.max(best, 2 * weight);
  }
  return best;
}

export function SessionFinder({ nodes, status, vendors, initial = "", onOpen, onClose }: Props) {
  const t = useT();
  const [q, setQ] = useState(initial);
  const [sel, setSel] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { input.current?.focus(); }, []);

  const all = useMemo<Item[]>(() => nodes.filter((n) => n.kind === "session").map((n) => {
    const vendor = vendors[n.id] ?? n.settings.device?.vendor;
    return {
      node: n,
      host: n.settings.host ?? n.settings.serial?.port ?? "",
      folder: ancestors(nodes, n.parent).reverse().map((a) => a.name).join(" / "),
      vendor,
      score: 0,
    };
  }), [nodes, vendors]);

  const items = useMemo(() => {
    const query = q.trim().toLowerCase();
    if (!query) return all.slice(0, MAX);
    return all
      .map((it) => ({ ...it, score: score(query, [[it.node.name, 3], [it.host, 2], [it.vendor ? VENDOR_NAMES[it.vendor] ?? it.vendor : "", 1], [it.folder, 1]]) }))
      .filter((it) => it.score > 0)
      .sort((a, b) => b.score - a.score || a.node.name.localeCompare(b.node.name))
      .slice(0, MAX);
  }, [q, all]);

  useEffect(() => setSel(0), [q]);

  const open = (i: number, background: boolean) => {
    const it = items[i];
    if (!it) return;
    onOpen(it.node.id, background);
    if (!background) onClose();
  };

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-ink-950/50 pt-[12vh]" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div role="dialog" aria-label={t("finder.title")} data-testid="finder"
        className="w-[36rem] overflow-hidden rounded-xl border border-ink-700/80 bg-ink-900 shadow-2xl shadow-black/60">
        <label className="flex items-center gap-2.5 border-b border-ink-800 px-4 py-3">
          <Search size={16} aria-hidden className="text-ink-500" />
          <input ref={input} value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("finder.placeholder")} aria-label={t("finder.placeholder")}
            spellCheck={false} data-testid="finder-input" className="min-w-0 flex-1 bg-transparent text-[15px] text-ink-50 outline-none placeholder:text-ink-500"
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") { e.preventDefault(); setSel((s) => Math.min(items.length - 1, s + 1)); }
              else if (e.key === "ArrowUp") { e.preventDefault(); setSel((s) => Math.max(0, s - 1)); }
              else if (e.key === "Enter") { e.preventDefault(); open(sel, e.ctrlKey || e.metaKey); }
              else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose(); }
            }} />
          <kbd className="rounded border border-ink-700 bg-ink-800/80 px-1.5 py-px font-sans text-[10px] text-ink-400">Esc</kbd>
        </label>
        <div className="px-4 pb-1 pt-2 text-[11px] font-semibold uppercase tracking-wider text-ink-500">
          {q.trim() ? t("finder.results", { n: items.length }) : t("finder.saved", { n: all.length })}
        </div>
        <div role="listbox" className="max-h-[50vh] overflow-auto px-2 pb-2">
          {items.map((it, i) => {
            const badge = it.vendor ? VENDOR_BADGES[it.vendor] : undefined;
            return (
              <button key={it.node.id} role="option" aria-selected={i === sel} data-id={it.node.id}
                onMouseMove={() => setSel(i)} onClick={(e) => open(i, e.ctrlKey || e.metaKey)}
                className={`flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left ${i === sel ? "bg-brand-500/15" : ""}`}>
                <StatusDot status={status[it.node.id]} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[13px] font-medium text-ink-50">{it.node.name}</span>
                  <span className="block truncate text-xs text-ink-500">
                    <span className="font-mono">{it.host}</span>{it.folder ? ` · ${it.folder}` : ""}
                  </span>
                </span>
                {badge && <span className="shrink-0 rounded px-1 py-px text-[9.5px] font-semibold" style={{ color: badge.color, background: `${badge.color}1f` }}>{badge.short}</span>}
                {i === sel && <kbd className="shrink-0 rounded border border-ink-700 px-1.5 py-px font-sans text-[10px] text-ink-400">Enter</kbd>}
              </button>
            );
          })}
          {items.length === 0 && <p className="px-3 py-6 text-center text-sm text-ink-500">{t("finder.none", { q })}</p>}
        </div>
        <div className="flex items-center gap-4 border-t border-ink-800 px-4 py-2 text-[11px] text-ink-500">
          <span><kbd className="font-sans text-ink-400">↑ ↓</kbd> {t("finder.move")}</span>
          <span><kbd className="font-sans text-ink-400">Enter</kbd> {t("finder.open")}</span>
          <span><kbd className="font-sans text-ink-400">Ctrl Enter</kbd> {t("finder.background")}</span>
          <span><kbd className="font-sans text-ink-400">Esc</kbd> {t("finder.close")}</span>
        </div>
      </div>
    </div>
  );
}
