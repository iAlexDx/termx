// Panel vacío de la vista dividida: "¿Qué sesión va en este panel?". Solo ofrece sesiones ya
// abiertas en otras pestañas (se mueven aquí sin reconectar), con su dirección.
import { useT } from "../../i18n";

export interface OpenElsewhere { key: number; name: string; up: boolean; host: string }

interface Props {
  open: OpenElsewhere[];
  onMove: (paneKey: number) => void;
}

export function PanePicker({ open, onMove }: Props) {
  const t = useT();
  return (
    <div className="flex h-full min-h-0 w-full items-start justify-center overflow-auto bg-ink-950 p-4" data-testid="pane-picker">
      <div className="w-full max-w-sm space-y-3">
        <h3 className="text-sm font-semibold text-ink-100">{t("split.pickTitle")}</h3>
        {open.length > 0 ? (
          <div>
            <div className="mb-1 text-[11px] font-semibold uppercase tracking-wider text-ink-500">{t("split.openTabs")}</div>
            {open.map((o) => (
              <button key={o.key} onClick={() => onMove(o.key)} data-testid="pick-open"
                className="flex h-7 w-full items-center gap-2 rounded px-2 text-left text-[13px] text-ink-200 hover:bg-brand-600 hover:text-white">
                <span className={`h-2 w-2 shrink-0 rounded-full ${o.up ? "bg-emerald-400" : "bg-red-500"}`} />
                <span className="min-w-0 flex-1 truncate">{o.name}</span>
                {o.host && o.host !== o.name && <span className="shrink-0 truncate font-mono text-[11px] opacity-70">{o.host}</span>}
              </button>
            ))}
          </div>
        ) : (
          <div className="space-y-1 text-[13px]" data-testid="pick-none">
            <p className="text-ink-300">{t("split.noneOpen")}</p>
            <p className="text-xs text-ink-500">{t("split.noneHint")}</p>
          </div>
        )}
      </div>
    </div>
  );
}
