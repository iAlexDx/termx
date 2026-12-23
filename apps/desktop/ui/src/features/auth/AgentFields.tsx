import { useCallback, useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { Label, btn, field, input } from "../../components/ui";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { agentKeys, type AgentKey } from "../../ipc/auth";
import { asCmdError } from "../../ipc/error";

interface Props {
  fingerprint: string;
  socket: string;
  onChange: (v: { fingerprint: string; socket: string }) => void;
}

/** Autenticación con el agente SSH: qué llave usar y, si hace falta, qué agente. */
export function AgentFields({ fingerprint, socket, onChange }: Props) {
  const t = useT();
  const [keys, setKeys] = useState<AgentKey[]>([]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async (path: string) => {
    try {
      setKeys(await agentKeys(path.trim() || null));
      setError(null);
    } catch (e) {
      setKeys([]);
      setError(errorText(t, asCmdError(e)));
    }
  }, [t]);
  useEffect(() => { void load(socket); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const missing = fingerprint !== "" && !keys.some((k) => k.fingerprint === fingerprint);
  return (
    <div className="space-y-2" data-testid="agent-fields">
      <div className="grid grid-cols-2 gap-3">
        <Label text={t("access.agentKey")} hint={t("access.agentKeyHint")}>
          <select className={`${field} w-full`} value={fingerprint} onChange={(e) => onChange({ fingerprint: e.target.value, socket })}>
            <option value="">{t("access.agentAll")}</option>
            {missing && <option value={fingerprint}>{t("access.agentMissing", { fp: fingerprint })}</option>}
            {/* Un certificado comparte huella con su llave: una sola entrada. */}
            {keys.filter((k, i) => keys.findIndex((x) => x.fingerprint === k.fingerprint) === i).map((k) => (
              <option key={k.fingerprint} value={k.fingerprint}>{k.comment || k.fingerprint} · {k.algorithm.replace(/@.*/, "")}</option>
            ))}
          </select>
        </Label>
        <Label text={t("access.agentSocket")} hint={t("access.agentSocketHint")}>
          <span className="flex gap-2">
            <input className={input} value={socket} placeholder={t("access.agentSocketDefault")} spellCheck={false}
              onChange={(e) => onChange({ fingerprint, socket: e.target.value })} onBlur={() => void load(socket)} />
            <button type="button" className={btn} title={t("access.agentRefresh")} aria-label={t("access.agentRefresh")}
              onClick={() => void load(socket)}><RefreshCw size={14} aria-hidden /></button>
          </span>
        </Label>
      </div>
      {error ? <p className="text-xs text-amber-400">{error}</p>
        : <p className="text-xs text-ink-500">{t("access.agentCount", { n: keys.length })}</p>}
    </div>
  );
}
