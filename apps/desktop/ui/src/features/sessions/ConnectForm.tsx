import { useState, type FormEvent } from "react";
import { field, input } from "../../components/ui";
import { DEFAULT_SERIAL, type ProfileNode, type Protocol, type SerialSettings } from "../../ipc/profiles";
import type { Auth, Target } from "../../ipc/session";
import { useT } from "../../i18n";
import { shortcutHint } from "../../app/shortcuts";
import { SerialFields } from "../serial/SerialFields";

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
    <form onSubmit={submit} className="mx-auto mt-12 w-full max-w-md space-y-3">
      <h1 className="text-lg font-semibold">{t("quick.title")}</h1>
      <p className="text-xs text-neutral-500">
        {t("quick.hint", { key: shortcutHint("palette") })}
      </p>
      <div role="radiogroup" aria-label={t("quick.protocol")} className="flex rounded border border-neutral-700 p-0.5 text-sm">
        {PROTOCOLS.map((p) => (
          <button key={p} type="button" role="radio" aria-checked={protocol === p} onClick={() => pick(p)}
            className={`flex-1 rounded py-1 ${protocol === p ? "bg-sky-700 text-white" : "text-neutral-400 hover:text-neutral-200"}`}>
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
            <span className="text-neutral-400">{t("quick.jump")}</span>
            <select className={`${field} w-full`} value={jumpId} onChange={(e) => setJumpId(e.target.value)}>
              <option value="">{t("quick.jumpNone")}</option>
              {bastions.map((b) => <option key={b.id} value={b.id}>{b.name}{b.settings.host ? ` · ${b.settings.host}` : ""}</option>)}
            </select>
          </label>
          {protocol === "ssh" && (
            <label className="flex items-center gap-2 text-sm text-neutral-400">
              <input type="checkbox" checked={legacy} onChange={(e) => setLegacy(e.target.checked)} />
              {t("quick.legacy")}
            </label>
          )}
        </>
      )}
      <label className="flex items-center gap-2 text-sm text-neutral-400">
        <input type="checkbox" checked={log} onChange={(e) => setLog(e.target.checked)} />
        {t("quick.log")}
      </label>
      <button type="submit"
        className="w-full rounded bg-sky-600 py-1.5 text-sm font-medium hover:bg-sky-500">
        {t("quick.connect")}
      </button>
    </form>
  );
}
