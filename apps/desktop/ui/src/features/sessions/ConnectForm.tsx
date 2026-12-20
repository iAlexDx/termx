import { useEffect, useState, type FormEvent } from "react";
import { Zap } from "lucide-react";
import { btnPrimary, field, input } from "../../components/ui";
import { DEFAULT_SERIAL, type ProfileNode, type Protocol, type SerialSettings } from "../../ipc/profiles";
import type { Auth, Target } from "../../ipc/session";
import { useT } from "../../i18n";
import { shortcutHint } from "../../app/shortcuts";
import { SerialFields } from "../serial/SerialFields";
import { hasCap } from "../../ipc/edition";
import { loggingGet } from "../../ipc/logging";

interface Props {
  /** Sesiones guardadas: las SSH se ofrecen como bastión. */
  nodes: ProfileNode[];
  onConnect: (target: Target, title: string) => void;
}

const PROTOCOLS: Protocol[] = ["ssh", "telnet", "serial"];
const DEFAULT_PORT: Record<Protocol, number> = { ssh: 22, telnet: 23, serial: 0 };

/** Conexión rápida sin guardar perfil. Para lo habitual, mejor el árbol de sesiones. */
export function ConnectForm({ nodes, onConnect }: Props) {
  const t = useT();
  const [protocol, setProtocol] = useState<Protocol>("ssh");
  const [host, setHost] = useState("");
  const [port, setPort] = useState(22);
  const [user, setUser] = useState("");
  const [useKey, setUseKey] = useState(false);
  const [password, setPassword] = useState("");
  const [keyPath, setKeyPath] = useState("~/.ssh/id_ed25519");
  const [passphrase, setPassphrase] = useState("");
  const [legacy, setLegacy] = useState(false);
  const [log, setLog] = useState(false);
  // Marcado de entrada si el ajuste global registra todas las sesiones.
  useEffect(() => { loggingGet().then((c) => setLog(c.enabled)).catch(() => {}); }, []);
  const [jumpId, setJumpId] = useState("");
  const [serial, setSerial] = useState<SerialSettings>(DEFAULT_SERIAL);

  // Solo sesiones SSH pueden hacer de bastión (el backend lo vuelve a comprobar).
  const bastions = nodes.filter((n) => n.kind === "session" && (n.settings.protocol ?? "ssh") === "ssh");

  const pick = (p: Protocol) => {
    setProtocol(p);
    if (port === DEFAULT_PORT[protocol]) setPort(DEFAULT_PORT[p]);
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const h = host.trim();
    const u = user.trim();
    if (protocol === "serial") {
      onConnect({ kind: "quick", protocol, host: "", port: 0, user: "", legacy: false, log, serial }, serial.port);
      return;
    }
    let auth: Auth | undefined;
    if (protocol === "ssh") {
      auth = useKey ? { kind: "key", path: keyPath, passphrase: passphrase || undefined } : { kind: "password", password };
    } else if (password) {
      auth = { kind: "password", password };
    }
    onConnect(
      { kind: "quick", protocol, host: h, port, user: u, auth, legacy, log, jumpId: jumpId || undefined },
      // Puerto en el título solo si no es el de siempre (varias sesiones al mismo host).
      `${u ? `${u}@` : ""}${h}${port && port !== (protocol === "telnet" ? 23 : 22) ? `:${port}` : ""}`,
    );
  };

  return (
    <div className="h-full overflow-auto bg-[radial-gradient(ellipse_80%_60%_at_50%_0%,color-mix(in_srgb,var(--color-brand-900)_35%,transparent),transparent)]">
    <form onSubmit={submit} className="mx-auto my-14 w-full max-w-md space-y-3.5 rounded-2xl border border-ink-800 bg-ink-900/80 p-6 shadow-2xl shadow-black/40 backdrop-blur">
      <div className="mb-1 flex items-start gap-3">
        <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-brand-500/15 text-brand-300 ring-1 ring-inset ring-brand-400/20">
          <Zap size={20} aria-hidden />
        </span>
        <div className="space-y-1">
          <h1 className="text-lg font-semibold tracking-tight text-ink-50">{t("quick.title")}</h1>
          <p className="text-xs leading-relaxed text-ink-400">
            {t("quick.hint", { key: shortcutHint("palette") })}
          </p>
        </div>
      </div>
      <div role="radiogroup" aria-label={t("quick.protocol")} className="flex gap-1 rounded-lg bg-ink-950/70 p-1 text-sm ring-1 ring-inset ring-ink-800">
        {/* Telnet y serie pueden quedar fuera de la edición (editions.json). */}
        {PROTOCOLS.filter((p) => p === "ssh" || hasCap(p)).map((p) => (
          <button key={p} type="button" role="radio" aria-checked={protocol === p} onClick={() => pick(p)}
            className={`flex-1 rounded-md py-1.5 font-medium transition-colors ${protocol === p ? "bg-ink-700/80 text-ink-50 shadow-sm ring-1 ring-inset ring-white/5" : "text-ink-400 hover:text-ink-200"}`}>
            {t(`protocols.${p}`)}
          </button>
        ))}
      </div>

      {protocol === "serial" ? (
        <SerialFields value={serial} onChange={setSerial} required />
      ) : (
        <>
          <div className="flex gap-2">
            <input className={input} placeholder={t("quick.host")} value={host} required
              onChange={(e) => setHost(e.target.value)} autoFocus />
            <input className={`${field} w-24`} type="number" min={1} max={65535} value={port} aria-label={t("editor.port")}
              onChange={(e) => setPort(Number(e.target.value))} />
          </div>
          <input className={input} placeholder={protocol === "ssh" ? t("quick.user") : t("quick.userOptional")}
            value={user} required={protocol === "ssh"} onChange={(e) => setUser(e.target.value)} />
          {protocol === "ssh" && (
            <label className="flex items-center gap-2 text-sm">
              <input type="checkbox" checked={useKey} onChange={(e) => setUseKey(e.target.checked)} />
              {t("quick.useKey")}
            </label>
          )}
          {protocol === "ssh" && useKey ? (
            <>
              <input className={input} placeholder={t("quick.keyPath")} value={keyPath}
                onChange={(e) => setKeyPath(e.target.value)} />
              <input className={input} type="password" placeholder={t("quick.passphrase")}
                value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />
            </>
          ) : (
            <input className={input} type="password" value={password} onChange={(e) => setPassword(e.target.value)}
              placeholder={protocol === "ssh" ? t("quick.password") : t("quick.passwordOptional")} />
          )}
          <label className="block space-y-1 text-sm">
            <span className="text-[13px] font-medium text-ink-300">{t("quick.jump")}</span>
            <select className={`${field} w-full`} value={jumpId} onChange={(e) => setJumpId(e.target.value)}>
              <option value="">{t("quick.jumpNone")}</option>
              {bastions.map((b) => <option key={b.id} value={b.id}>{b.name}{b.settings.host ? ` · ${b.settings.host}` : ""}</option>)}
            </select>
          </label>
          {protocol === "ssh" && (
            <label className="flex items-center gap-2 text-sm text-ink-400">
              <input type="checkbox" checked={legacy} onChange={(e) => setLegacy(e.target.checked)} />
              {t("quick.legacy")}
            </label>
          )}
        </>
      )}
      <label className="flex items-center gap-2 text-sm text-ink-400">
        <input type="checkbox" checked={log} onChange={(e) => setLog(e.target.checked)} />
        {t("quick.log")}
      </label>
      <button type="submit" className={`${btnPrimary} w-full py-2`}>
        {t("quick.connect")}
      </button>
    </form>
    </div>
  );
}
