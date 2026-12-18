import { useEffect, useMemo, useState } from "react";
import { profilesSearch, type SearchHit } from "../../ipc/profiles";
import { useT } from "../../i18n";

export interface PaletteAction {
  id: string;
  label: string;
  hint?: string;
  run: () => void;
}

interface Props {
  actions: PaletteAction[];
  onConnect: (id: string) => void;
  onClose: () => void;
}

type Row = { kind: "session"; hit: SearchHit } | { kind: "action"; action: PaletteAction };

/** Ctrl+K: buscar sesiones guardadas (nombre, carpeta, host) y ejecutar acciones. */
export function CommandPalette({ actions, onConnect, onClose }: Props) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [sel, setSel] = useState(0);

  useEffect(() => {
    let live = true;
    profilesSearch(query, 12).then((h) => live && setHits(h)).catch(() => {});
    return () => { live = false; };
  }, [query]);

  const rows: Row[] = useMemo(() => {
    const q = query.trim().toLowerCase();
    const acts = actions.filter((a) => !q || a.label.toLowerCase().includes(q));
    return [
      ...hits.map((hit) => ({ kind: "session" as const, hit })),
      ...acts.map((action) => ({ kind: "action" as const, action })),
    ];
  }, [hits, actions, query]);

  useEffect(() => setSel(0), [query]);

  const choose = (r: Row | undefined) => {
    if (!r) return;
    onClose();
    if (r.kind === "session") onConnect(r.hit.id);
    else r.action.run();
  };

  return (
    <div className="fixed inset-0 z-50 flex justify-center bg-black/50 pt-24" onMouseDown={onClose}>
      <div className="h-fit w-[36rem] overflow-hidden rounded-lg border border-neutral-700 bg-neutral-900 shadow-2xl"
        onMouseDown={(e) => e.stopPropagation()}>
        <input autoFocus value={query} onChange={(e) => setQuery(e.target.value)}
          placeholder={t("palette.placeholder")}
          className="w-full border-b border-neutral-800 bg-transparent px-4 py-3 text-sm outline-none"
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") { e.preventDefault(); setSel((s) => Math.min(s + 1, rows.length - 1)); }
            else if (e.key === "ArrowUp") { e.preventDefault(); setSel((s) => Math.max(s - 1, 0)); }
            else if (e.key === "Enter") { e.preventDefault(); choose(rows[sel]); }
            else if (e.key === "Escape") { e.preventDefault(); onClose(); }
          }} />
        <ul className="max-h-80 overflow-auto py-1 text-sm">
          {rows.length === 0 && <li className="px-4 py-3 text-neutral-500">{t("palette.empty")}</li>}
          {rows.map((r, i) => (
            <li key={r.kind === "session" ? `s${r.hit.id}` : `a${r.action.id}`}
              onMouseEnter={() => setSel(i)} onClick={() => choose(r)}
              className={`flex cursor-pointer items-center justify-between px-4 py-2 ${i === sel ? "bg-sky-900/50" : ""}`}>
              {r.kind === "session" ? (
                <>
                  <span>
                    <span className="text-neutral-100">{r.hit.name}</span>
                    {r.hit.path.length > 0 && <span className="ml-2 text-xs text-neutral-500">{r.hit.path.join(" / ")}</span>}
                  </span>
                  <span className="font-mono text-xs text-neutral-500">{r.hit.host}</span>
                </>
              ) : (
                <>
                  <span className="text-neutral-300">› {r.action.label}</span>
                  {r.action.hint && <kbd className="text-xs text-neutral-500">{r.action.hint}</kbd>}
                </>
              )}
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
