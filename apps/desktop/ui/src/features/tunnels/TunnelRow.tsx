import { field } from "../../components/ui";
import type { TunnelKind, TunnelSpec } from "../../ipc/profiles";
import { useT } from "../../i18n";

export const EMPTY_TUNNEL: TunnelSpec = { kind: "local", bindAddr: "", bindPort: 0, destHost: "", destPort: 0 };

const isPublic = (addr: string) => addr !== "" && !["127.0.0.1", "localhost", "::1"].includes(addr.trim());

interface Props {
  value: TunnelSpec;
  onChange: (v: TunnelSpec) => void;
  /** Botón al final de la fila (quitar, abrir…). */
  action?: React.ReactNode;
}

/** Una fila de túnel: tipo, dónde escuchar y (salvo SOCKS) a dónde ir. */
export function TunnelRow({ value, onChange, action }: Props) {
  const t = useT();
  const set = <K extends keyof TunnelSpec>(k: K, v: TunnelSpec[K]) => onChange({ ...value, [k]: v });
  const help = { local: "tunnels.helpLocal", remote: "tunnels.helpRemote", dynamic: "tunnels.helpDynamic" } as const;
  const num = (s: string) => Math.max(0, Math.min(65535, Number(s) || 0));
  return (
    <div className="space-y-1">
      <div className="flex items-center gap-2">
        <select aria-label={t("tunnels.kind")} className={`${field} w-44`} value={value.kind}
          onChange={(e) => set("kind", e.target.value as TunnelKind)}>
          <option value="local">{t("tunnels.kindLocal")}</option>
          <option value="remote">{t("tunnels.kindRemote")}</option>
          <option value="dynamic">{t("tunnels.kindDynamic")}</option>
        </select>
        <input aria-label={t("tunnels.bindAddr")} className={`${field} w-28`} placeholder="127.0.0.1"
          value={value.bindAddr} onChange={(e) => set("bindAddr", e.target.value.trim())} />
        <span className="text-neutral-500">:</span>
        <input aria-label={t("tunnels.bindPort")} className={`${field} w-20`} type="number" min={0} max={65535}
          placeholder={t("tunnels.bindPort")} value={value.bindPort || ""} required={value.kind !== "remote"}
          onChange={(e) => set("bindPort", num(e.target.value))} />
        {value.kind !== "dynamic" && (
          <>
            <span className="text-neutral-500">→</span>
            <input aria-label={t("tunnels.destHost")} className={`${field} min-w-0 flex-1`} placeholder={t("tunnels.destHost")}
              value={value.destHost} required onChange={(e) => set("destHost", e.target.value.trim())} />
            <span className="text-neutral-500">:</span>
            <input aria-label={t("tunnels.destPort")} className={`${field} w-20`} type="number" min={1} max={65535}
              placeholder={t("tunnels.destPort")} value={value.destPort || ""} required
              onChange={(e) => set("destPort", num(e.target.value))} />
          </>
        )}
        {value.kind === "dynamic" && <span className="flex-1" />}
        {action}
      </div>
      <p className="text-xs text-neutral-500">{t(help[value.kind])}</p>
      {isPublic(value.bindAddr) && (
        <p className="text-xs text-amber-400">{t("tunnels.publicWarning", { addr: value.bindAddr })}</p>
      )}
    </div>
  );
}
