import { Label, field, input } from "../../components/ui";
import { useT } from "../../i18n";
import type { ProxySetting } from "../../ipc/profiles";
import type { CredentialMeta } from "../../ipc/vault";

/** `http://10.0.0.1:3128`, para mostrar de dónde se hereda. */
export const proxyText = (p: ProxySetting, none: string) =>
  p.kind === "none" ? none : `${p.kind}://${p.host}:${p.port}`;

export const DEFAULT_PROXY: ProxySetting = { kind: "socks5", host: "", port: 1080 };

interface Props {
  /** `undefined` = heredar. */
  value: ProxySetting | undefined;
  onChange: (v: ProxySetting | undefined) => void;
  inheritText: string;
  /** `null` = bóveda bloqueada. */
  creds: CredentialMeta[] | null;
  onUnlock: () => void;
}

/** Proxy por el que sale la conexión. */
export function ProxyFields({ value, onChange, inheritText, creds, onUnlock }: Props) {
  const t = useT();
  const pick = (kind: string) => {
    if (kind === "") onChange(undefined);
    else if (kind === "none") onChange({ kind: "none", host: "", port: 0 });
    else {
      const keep = value && value.kind !== "none" ? value : DEFAULT_PROXY;
      const next = kind as "http" | "socks5";
      // Cambiar de tipo cambia el puerto solo si seguía siendo el habitual del otro.
      const usual = keep.port === 1080 || keep.port === 3128;
      onChange({ ...keep, kind: next, port: usual ? (next === "http" ? 3128 : 1080) : keep.port });
    }
  };
  const on = value && value.kind !== "none" ? value : null;
  const passwords = (creds ?? []).filter((c) => c.kind === "password");
  return (
    <div className="space-y-2" data-testid="proxy-fields">
      <div className="flex items-center gap-3 text-sm">
        <span className="text-ink-400">{t("access.proxy")}</span>
        <select className={field} aria-label={t("access.proxy")} value={value?.kind ?? ""} onChange={(e) => pick(e.target.value)}>
          <option value="">{t("editor.inherit", { value: inheritText })}</option>
          <option value="none">{t("access.proxyNone")}</option>
          <option value="socks5">SOCKS5</option>
          <option value="http">HTTP (CONNECT)</option>
        </select>
        {on && <span className="text-xs text-ink-500">{t("access.proxyHint")}</span>}
      </div>
      {on && (
        <div className="grid grid-cols-[1fr_6rem_1fr] gap-3">
          <Label text={t("access.proxyHost")}>
            <input className={input} required value={on.host} onChange={(e) => onChange({ ...on, host: e.target.value })} />
          </Label>
          <Label text={t("access.proxyPort")}>
            <input className={input} type="number" min={1} max={65535} required value={on.port || ""}
              onChange={(e) => onChange({ ...on, port: Number(e.target.value) })} />
          </Label>
          <Label text={t("access.proxyCred")}>
            {creds ? (
              <select className={`${field} w-full`} value={on.credentialId ?? ""}
                onChange={(e) => onChange({ ...on, credentialId: e.target.value || undefined })}>
                <option value="">{t("access.proxyNoAuth")}</option>
                {passwords.map((c) => <option key={c.id} value={c.id}>{c.label}{c.username ? ` · ${c.username}` : ""}</option>)}
              </select>
            ) : (
              <button type="button" className={`${field} w-full text-left text-ink-300`} onClick={onUnlock}>
                {on.credentialId ? t("editor.vaultCredential") : t("access.proxyUnlock")}
              </button>
            )}
          </Label>
        </div>
      )}
    </div>
  );
}
