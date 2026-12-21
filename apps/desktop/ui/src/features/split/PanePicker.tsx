// Panel vacío de la vista dividida: "¿Qué sesión va en este panel?".
// Sesiones abiertas en otras pestañas (se mueven aquí), sesiones guardadas o terminal local.
import { useMemo, useState } from "react";
import { Search, SquareTerminal } from "lucide-react";
import type { ProfileNode } from "../../ipc/profiles";
import { useT } from "../../i18n";

export interface OpenElsewhere { key: number; name: string; up: boolean }

interface Props {
  open: OpenElsewhere[];
  nodes: ProfileNode[];
  onMove: (paneKey: number) => void;
  onSaved: (id: string) => void;
  onLocal: () => void;
}

export function PanePicker({ open, nodes, onMove, onSaved, onLocal }: Props) {
  const t = useT();
  const [q, setQ] = useState("");
  const saved = useMemo(() => {
    const needle = q.trim().toLowerCase();
    return nodes.filter((n) => n.kind === "session")
      .filter((n) => !needle || n.name.toLowerCase().includes(needle) || (n.settings.host ?? "").toLowerCase().includes(needle))
      .slice(0, 50);
  }, [nodes, q]);
  const row = "flex h-7 w-full items-center gap-2 rounded px-2 text-left text-[13px] text-ink-200 hover:bg-brand-600 hover:text-white";
  return (
    <div className="flex h-full min-h-0 items-start justify-center overflow-auto bg-ink-950 p-4" data-testid="pane-picker">
      <div className="w-full max-w-sm space-y-3">
        <h3 className="text-sm font-semibold text-ink-100">{t("split.pickTitle")}</h3>
        {open.length > 0 && (
          <div>
            <div className="mb-1 text-[11px] font-semibold uppercase tracking-wider text-ink-500">{t("split.openTabs")}</div>
            {open.map((o) => (
              <button key={o.key} className={row} onClick={() => onMove(o.key)} data-testid="pick-open">
                <span className={`h-2 w-2 shrink-0 rounded-full ${o.up ? "bg-emerald-400" : "bg-red-500"}`} />
                <span className="truncate">{o.name}</span>
              </button>
            ))}
          </div>
        )}
        <div>
          <div className="mb-1 text-[11px] font-semibold uppercase tracking-wider text-ink-500">{t("split.saved")}</div>
          <label className="mb-1 flex h-7 items-center gap-2 rounded-md border border-ink-800 bg-ink-900 px-2">
            <Search size={13} aria-hidden className="text-ink-500" />
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("tree.search")}
              className="min-w-0 flex-1 bg-transparent text-[13px] text-ink-100 outline-none placeholder:text-ink-600" />
          </label>
          <div className="max-h-48 overflow-auto">
            {saved.map((n) => (
              <button key={n.id} className={row} onClick={() => onSaved(n.id)} data-testid="pick-saved">
                <span className="h-2 w-2 shrink-0 rounded-full border border-ink-500" />
                <span className="min-w-0 flex-1 truncate">{n.name}</span>
                {n.settings.host && n.settings.host !== n.name && <span className="truncate font-mono text-[11px] opacity-70">{n.settings.host}</span>}
              </button>
            ))}
          </div>
        </div>
        <button className="flex h-8 w-full items-center justify-center gap-2 rounded-md border border-ink-700 text-[13px] text-ink-200 hover:bg-ink-800"
          onClick={onLocal} data-testid="pick-local">
          <SquareTerminal size={14} aria-hidden />{t("newtab.mode.local")}
        </button>
      </div>
    </div>
  );
}
