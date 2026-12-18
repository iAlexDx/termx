// Túneles de la sesión enfocada: los del perfil y los abiertos a mano, con su tráfico.
import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { Modal, btnPrimary, formatBytes } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import type { TunnelSpec } from "../../ipc/profiles";
import type { SessionId } from "../../ipc/session";
import { tunnelAdd, tunnelRemove, tunnelsList, tunnelText, type TunnelInfo } from "../../ipc/tunnels";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { EMPTY_TUNNEL, TunnelRow } from "./TunnelRow";

interface Props {
  sessionId: SessionId | null;
  notSsh: boolean;
  onClose: () => void;
  /** Cambió el número de túneles (para la barra de estado). */
  onCount?: (n: number) => void;
}

export function TunnelsPanel({ sessionId, notSsh, onClose, onCount }: Props) {
  const t = useT();
  const [items, setItems] = useState<TunnelInfo[]>([]);
  const [draft, setDraft] = useState<TunnelSpec>(EMPTY_TUNNEL);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const countRef = useRef(onCount);
  countRef.current = onCount;
  const show = useCallback((list: TunnelInfo[]) => {
    setItems((prev) => {
      if (prev.length !== list.length) countRef.current?.(list.length);
      return list;
    });
  }, []);

  // Los contadores de tráfico se refrescan mientras el panel está abierto.
  useEffect(() => {
    if (sessionId === null) return;
    let stop = false;
    const tick = () => tunnelsList(sessionId).then((l) => { if (!stop) show(l); }).catch(() => {});
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => { stop = true; window.clearInterval(timer); };
  }, [sessionId, show]);

  const add = async (e: FormEvent) => {
    e.preventDefault();
    if (sessionId === null) return;
    setBusy(true);
    setError(null);
    try {
      show(await tunnelAdd(sessionId, draft));
      setDraft({ ...EMPTY_TUNNEL, kind: draft.kind });
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    } finally {
      setBusy(false);
    }
  };

  const remove = async (id: number) => {
    if (sessionId === null) return;
    try {
      show(await tunnelRemove(sessionId, id));
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    }
  };

  return (
    <Modal title={t("tunnels.title")} onClose={onClose} wide>
      {sessionId === null ? (
        <p className="text-sm text-neutral-400">{notSsh ? t("tunnels.notSsh") : t("tunnels.noSession")}</p>
      ) : (
        <div className="space-y-4">
          <ul className="space-y-1 text-sm" data-testid="tunnel-list">
            {items.length === 0 && <li className="text-neutral-500">{t("tunnels.empty")}</li>}
            {items.map((x) => (
              <li key={x.id} className="flex items-center gap-3 rounded border border-neutral-800 px-3 py-1.5">
                <span className="font-mono">{tunnelText(x)}</span>
                {x.fromProfile && <span className="rounded bg-neutral-800 px-1.5 text-xs text-neutral-400">{t("tunnels.fromProfile")}</span>}
                <span className="flex-1 text-right text-xs text-neutral-500">
                  {t("tunnels.stats", { active: x.active, total: x.total, out: formatBytes(x.bytesOut), in: formatBytes(x.bytesIn) })}
                </span>
                <button onClick={() => void remove(x.id)} className="text-xs text-neutral-400 hover:text-red-400">{t("tunnels.remove")}</button>
              </li>
            ))}
          </ul>
          <form onSubmit={add} className="space-y-2 border-t border-neutral-800 pt-3">
            <TunnelRow value={draft} onChange={setDraft}
              action={<button className={btnPrimary} disabled={busy}>{t("tunnels.add")}</button>} />
            {error && <p role="alert" className="text-sm text-red-400">{error}</p>}
          </form>
        </div>
      )}
    </Modal>
  );
}
