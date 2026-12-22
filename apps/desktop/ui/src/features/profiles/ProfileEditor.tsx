import { useEffect, useState, type FormEvent } from "react";
import { Label, Modal, btn, btnPrimary, field, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  DEFAULT_SERIAL, profileAdd, profileUpdate,
  type AuthSetting, type ProfileNode, type Protocol, type ProxySetting, type SerialSettings, type Settings, type TunnelSpec,
} from "../../ipc/profiles";
import { tunnelText } from "../../ipc/tunnels";
import { hasCap } from "../../ipc/edition";
import { AgentFields } from "../auth/AgentFields";
import { ProxyFields, proxyText } from "../auth/ProxyFields";
import { SerialFields } from "../serial/SerialFields";
import { EMPTY_TUNNEL, TunnelRow } from "../tunnels/TunnelRow";
import { vaultList, vaultStatus, type CredentialMeta } from "../../ipc/vault";
import { useDialogs } from "../dialogs/Dialogs";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import type { EditRequest } from "./SessionTree";
import { VENDORS, ancestors, inherited } from "./tree";
import { LogFields } from "../logging/LogFields";
import { hasOwnLog, logInherit, logToSettings, settingsToLog } from "../logging/profileLog";
import { DEFAULT_LOG, loggingGet, type LogConfig } from "../../ipc/logging";

type Tri = "" | "yes" | "no";
type TunnelMode = "" | "own" | "none";
/** "" = heredar · "__direct" = conexión directa · id = bastión. */
const DIRECT = "__direct";
type AuthMode = "" | "prompt" | "vault" | "keyFile" | "agent";

const toTri = (b: boolean | undefined): Tri => (b === undefined ? "" : b ? "yes" : "no");
const fromTri = (t: Tri) => (t === "" ? undefined : t === "yes");
const opt = (s: string) => (s.trim() === "" ? undefined : s.trim());

interface Props {
  request: EditRequest;
  nodes: ProfileNode[];
  onClose: () => void;
  onSaved: () => void;
}

/** Editor de carpeta o sesión. Lo que se deja vacío se hereda (se muestra de dónde). */
export function ProfileEditor({ request, nodes, onClose, onSaved }: Props) {
  const t = useT();
  const dialogs = useDialogs();
  const node = request.mode === "edit" ? request.node : null;
  const kind = node?.kind ?? (request.mode === "new" ? request.kind : "session");
  const parent = node ? node.parent : request.mode === "new" ? request.parent : null;
  const s: Settings = node?.settings ?? {};

  const [name, setName] = useState(node?.name ?? "");
  const [host, setHost] = useState(s.host ?? "");
  const [port, setPort] = useState(s.port?.toString() ?? "");
  const [username, setUsername] = useState(s.username ?? "");
  const [authMode, setAuthMode] = useState<AuthMode>((s.auth?.kind as AuthMode) ?? "");
  const [credentialId, setCredentialId] = useState(s.auth?.kind === "vault" ? s.auth.credentialId : "");
  const [keyPath, setKeyPath] = useState(s.auth?.kind === "keyFile" ? s.auth.path : "~/.ssh/id_ed25519");
  const [passCred, setPassCred] = useState(s.auth?.kind === "keyFile" ? s.auth.passphraseCredentialId ?? "" : "");
  const [certPath, setCertPath] = useState(s.auth?.kind === "keyFile" ? s.auth.certificatePath ?? "" : "");
  const [agent, setAgent] = useState({
    fingerprint: s.auth?.kind === "agent" ? s.auth.fingerprint ?? "" : "",
    socket: s.auth?.kind === "agent" ? s.auth.socket ?? "" : "",
  });
  const [proxy, setProxy] = useState<ProxySetting | undefined>(s.proxy);
  const [legacy, setLegacy] = useState<Tri>(toTri(s.legacyAlgorithms));
  const [vendor, setVendor] = useState(s.device?.vendor ?? "");
  const [force, setForce] = useState(s.device?.force ?? false);
  const [log, setLog] = useState<Partial<LogConfig>>(settingsToLog(s));
  const [globalLog, setGlobalLog] = useState<LogConfig>(DEFAULT_LOG);
  const [autoReconnect, setAutoReconnect] = useState<Tri>(toTri(s.autoReconnect));
  const [color, setColor] = useState(s.color ?? "");
  const [keepalive, setKeepalive] = useState(s.keepaliveSecs?.toString() ?? "");
  const [notes, setNotes] = useState(node?.notes ?? "");
  const [protocol, setProtocol] = useState<Protocol | "">(s.protocol ?? "");
  const [jump, setJump] = useState(s.jump === undefined ? "" : s.jump === "" ? DIRECT : s.jump);
  const [serial, setSerial] = useState<SerialSettings>(s.serial ?? DEFAULT_SERIAL);
  const [tunnelMode, setTunnelMode] = useState<TunnelMode>(
    s.tunnels === undefined ? "" : s.tunnels.length ? "own" : "none");
  const [tunnels, setTunnels] = useState<TunnelSpec[]>(s.tunnels?.length ? s.tunnels : []);
  const [creds, setCreds] = useState<CredentialMeta[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadCreds = async () => {
    const st = await vaultStatus();
    if (st.unlocked) setCreds(await vaultList());
    else setCreds(null);
  };
  useEffect(() => { void loadCreds(); }, []);
  useEffect(() => { loggingGet().then(setGlobalLog).catch(() => {}); }, []);

  const inh = <K extends keyof Settings>(k: K, show: (v: NonNullable<Settings[K]>) => string, fallback: string) => {
    const i = inherited(nodes, parent, k);
    return i && i.value !== undefined ? t("editor.inheritedFrom", { value: show(i.value as NonNullable<Settings[K]>), from: i.from }) : fallback;
  };
  const triLabel = (b: boolean) => (b ? t("common.yes") : t("common.no")).toLowerCase();
  const credLabel = (id: string) => creds?.find((c) => c.id === id)?.label ?? t("editor.vaultCredential");
  const authLabel = (a: AuthSetting) =>
    a.kind === "prompt" ? t("editor.authPromptShort") : a.kind === "vault" ? credLabel(a.credentialId)
      : a.kind === "agent" ? t("access.authAgent") : t("editor.authKey", { path: a.path });

  // Protocolo efectivo (propio o heredado) para decidir qué campos mostrar.
  const effProtocol: Protocol = protocol || (inherited(nodes, parent, "protocol")?.value as Protocol | undefined) || "ssh";
  const isSerial = effProtocol === "serial";
  // Bastiones posibles: sesiones SSH que no sean esta misma.
  const bastions = nodes.filter((n) => n.kind === "session" && n.id !== node?.id && (n.settings.protocol ?? "ssh") === "ssh");
  const nodeName = (id: string) => nodes.find((n) => n.id === id)?.name ?? "?";

  const build = (): Settings => {
    let auth: AuthSetting | undefined;
    if (authMode === "prompt") auth = { kind: "prompt" };
    if (authMode === "vault" && credentialId) auth = { kind: "vault", credentialId };
    if (authMode === "keyFile") auth = { kind: "keyFile", path: keyPath, passphraseCredentialId: passCred || null, certificatePath: opt(certPath) };
    if (authMode === "agent") auth = { kind: "agent", fingerprint: opt(agent.fingerprint), socket: opt(agent.socket) };
    const v = VENDORS.find((x) => x.vendor === vendor);
    return {
      host: opt(host),
      port: port ? Number(port) : undefined,
      username: opt(username),
      auth,
      legacyAlgorithms: fromTri(legacy),
      device: v ? { vendor: v.vendor, os: v.os, force } : undefined,
      ...logToSettings(log),
      autoReconnect: fromTri(autoReconnect),
      color: opt(color),
      keepaliveSecs: keepalive ? Number(keepalive) : undefined,
      protocol: protocol || undefined,
      jump: jump === "" ? undefined : jump === DIRECT ? "" : jump,
      proxy: isSerial ? undefined : proxy && proxy.kind !== "none" ? { ...proxy, host: proxy.host.trim() } : proxy,
      tunnels: tunnelMode === "" ? undefined : tunnelMode === "none" ? [] : tunnels,
      // En carpetas, los ajustes serie solo se guardan si la carpeta es de serie.
      serial: isSerial && (kind === "session" || protocol === "serial") ? serial : undefined,
    };
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    try {
      if (node) await profileUpdate(node.id, name, build(), notes);
      else await profileAdd(parent, kind, name, build());
      onSaved();
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    }
  };

  const triSelect = (value: Tri, set: (t: Tri) => void, inheritedText: string) => (
    <select className={`${field} w-full`} value={value} onChange={(e) => set(e.target.value as Tri)}>
      <option value="">{t("editor.inherit", { value: inheritedText })}</option>
      <option value="yes">{t("common.yes")}</option>
      <option value="no">{t("common.no")}</option>
    </select>
  );

  const title = node
    ? t(kind === "folder" ? "editor.editFolder" : "editor.editSession")
    : t(kind === "folder" ? "editor.newFolder" : "editor.newSession");
  const parentName = parent ? nodes.find((n) => n.id === parent)?.name : null;

  return (
    <Modal title={title} onClose={onClose} wide>
      <form onSubmit={submit} className="space-y-3">
        <p className="text-xs text-ink-500">
          {parentName ? t("editor.inside", { name: parentName }) : t("editor.atRoot")}
          {t("editor.inheritNote")}
          {kind === "folder" ? t("editor.inheritNoteFolder") : "."}
        </p>
        <div className="grid grid-cols-3 gap-3">
          <Label text={t("editor.name")}><input className={input} autoFocus required value={name} onChange={(e) => setName(e.target.value)} /></Label>
          <Label text={t("editor.protocol")}>
            <select className={`${field} w-full`} value={protocol} onChange={(e) => setProtocol(e.target.value as Protocol | "")}>
              <option value="">{t("editor.inherit", { value: inh("protocol", (v) => t(`protocols.${v}`), t("protocols.ssh")) })}</option>
              <option value="ssh">{t("protocols.ssh")}</option>
              {(hasCap("telnet") || protocol === "telnet") && <option value="telnet">{t("protocols.telnet")}</option>}
              {(hasCap("serial") || protocol === "serial") && <option value="serial">{t("protocols.serial")}</option>}
            </select>
          </Label>
          <Label text={t("editor.jump")} hint={isSerial ? undefined : t("editor.jumpHint")}>
            <select className={`${field} w-full`} value={jump} disabled={isSerial} onChange={(e) => setJump(e.target.value)}>
              <option value="">{t("editor.inherit", { value: inh("jump", (v) => (v === "" ? t("editor.jumpDirect") : nodeName(v)), t("editor.jumpDirect")) })}</option>
              <option value={DIRECT}>{t("editor.jumpDirect")}</option>
              {bastions.map((b) => <option key={b.id} value={b.id}>{b.name}{b.settings.host ? ` · ${b.settings.host}` : ""}</option>)}
            </select>
          </Label>
        </div>
        {isSerial && (kind === "session" || protocol === "serial") && (
          <fieldset className="rounded-md border border-ink-800 p-3">
            <legend className="px-1 text-xs text-ink-400">{t("editor.serialSection")}</legend>
            <SerialFields value={serial} onChange={setSerial} required={kind === "session"} />
          </fieldset>
        )}
        <div className="grid grid-cols-3 gap-3">
          <Label text={t("editor.host")}>
            <input className={input} value={host} onChange={(e) => setHost(e.target.value)} disabled={isSerial}
              placeholder={isSerial ? t("editor.hostSerial") : inh("host", (v) => v, kind === "session" ? t("editor.required") : "—")}
              required={kind === "session" && !isSerial && !inherited(nodes, parent, "host")} />
          </Label>
          <Label text={t("editor.port")}>
            <input className={input} type="number" min={1} max={65535} value={port} onChange={(e) => setPort(e.target.value)}
              disabled={isSerial} placeholder={inh("port", (v) => String(v), effProtocol === "telnet" ? "23" : "22")} />
          </Label>
          <Label text={t("editor.username")}>
            <input className={input} value={username} onChange={(e) => setUsername(e.target.value)}
              placeholder={inh("username", (v) => v, t("editor.usernameDefault"))} />
          </Label>
          <Label text={t("editor.auth")}>
            <select className={`${field} w-full`} value={authMode} onChange={(e) => setAuthMode(e.target.value as AuthMode)}>
              <option value="">{t("editor.inherit", { value: inh("auth", authLabel, t("editor.authPromptShort")) })}</option>
              <option value="prompt">{t("editor.authPrompt")}</option>
              <option value="vault">{t("editor.authVault")}</option>
              <option value="keyFile">{t("editor.authKeyFile")}</option>
              {(effProtocol === "ssh" || authMode === "agent") && <option value="agent">{t("access.authAgent")}</option>}
            </select>
          </Label>
          <Label text={t("editor.legacy")}>{triSelect(legacy, setLegacy, inh("legacyAlgorithms", triLabel, triLabel(false)))}</Label>
        </div>

        {authMode === "vault" && (
          creds ? (
            <Label text={t("editor.credential")}>
              <select className={`${field} w-full`} required value={credentialId} onChange={(e) => setCredentialId(e.target.value)}>
                <option value="">{t("editor.chooseCredential")}</option>
                {creds.map((c) => (
                  <option key={c.id} value={c.id}>{c.label} · {c.kind === "password" ? t("editor.kindPassword") : t("editor.kindKey")}{c.username ? ` · ${c.username}` : ""}</option>
                ))}
              </select>
            </Label>
          ) : (
            <button type="button" className={btn}
              onClick={async () => { if (await dialogs.unlockVault(t("editor.unlockReason"))) await loadCreds(); }}>
              {t("editor.unlockToChoose")}
            </button>
          )
        )}
        {authMode === "keyFile" && (
          <div className="grid grid-cols-2 gap-3">
            <Label text={t("editor.keyPath")}><input className={input} required value={keyPath} onChange={(e) => setKeyPath(e.target.value)} /></Label>
            <Label text={t("editor.passphraseCred")}>
              <select className={`${field} w-full`} value={passCred} onChange={(e) => setPassCred(e.target.value)}>
                <option value="">{t("editor.noPassphrase")}</option>
                {(creds ?? []).filter((c) => c.kind === "password").map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
              </select>
            </Label>
            <div className="col-span-2">
              <Label text={t("access.certPath")} hint={t("access.certPathHint")}>
                <input className={input} value={certPath} onChange={(e) => setCertPath(e.target.value)} placeholder={`${keyPath}-cert.pub`} />
              </Label>
            </div>
          </div>
        )}
        {authMode === "agent" && <AgentFields {...agent} onChange={setAgent} />}

        <div className="grid grid-cols-3 gap-3">
          <Label text={t("editor.vendor")}>
            <select className={`${field} w-full`} value={vendor} onChange={(e) => setVendor(e.target.value)}>
              <option value="">{t("editor.inherit", { value: inh("device", (d) => VENDORS.find((v) => v.vendor === d.vendor)?.label ?? d.vendor, t("editor.autoDetect")) })}</option>
              {VENDORS.map((v) => <option key={v.vendor} value={v.vendor}>{v.label}</option>)}
            </select>
          </Label>
          <Label text={t("editor.autoReconnect")}>{triSelect(autoReconnect, setAutoReconnect, inh("autoReconnect", triLabel, triLabel(false)))}</Label>
          <Label text={t("editor.keepalive")}>
            <input className={input} type="number" min={0} value={keepalive} onChange={(e) => setKeepalive(e.target.value)}
              placeholder={inh("keepaliveSecs", (v) => String(v), "30")} />
          </Label>
          <Label text={t("editor.color")}>
            <div className="flex gap-2">
              <input type="color" className="h-8 w-10 rounded-md bg-transparent" value={color || "#525252"} onChange={(e) => setColor(e.target.value)} />
              <input className={input} value={color} onChange={(e) => setColor(e.target.value)} placeholder={inh("color", (v) => v, t("common.none"))} />
            </div>
          </Label>
        </div>
        {vendor && (
          <label className="flex items-center gap-2 text-sm text-ink-400">
            <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />
            {t("editor.force")}
          </label>
        )}
        {!isSerial && (
          <ProxyFields value={proxy} onChange={setProxy} creds={creds}
            inheritText={inh("proxy", (v) => proxyText(v, t("access.proxyNone")), t("access.proxyNone"))}
            onUnlock={async () => { if (await dialogs.unlockVault(t("editor.unlockReason"))) await loadCreds(); }} />
        )}
        {effProtocol === "ssh" && hasCap("tunnels") && (
          <div className="space-y-2">
            <div className="flex items-center gap-3 text-sm">
              <span className="text-ink-400">{t("editor.tunnels")}</span>
              <select className={field} aria-label={t("editor.tunnels")} value={tunnelMode} onChange={(e) => {
                const m = e.target.value as TunnelMode;
                setTunnelMode(m);
                if (m === "own" && tunnels.length === 0) setTunnels([{ ...EMPTY_TUNNEL }]);
              }}>
                <option value="">{t("editor.tunnelsInherit", {
                  value: inh("tunnels", (v) => (v.length ? v.map(tunnelText).join(", ") : t("editor.tunnelsNone")), t("editor.tunnelsNone")),
                })}</option>
                <option value="own">{t("editor.tunnelsOwn")}</option>
                <option value="none">{t("editor.tunnelsNone")}</option>
              </select>
              {tunnelMode === "own" && (
                <button type="button" className="text-xs text-brand-400 hover:text-brand-300"
                  onClick={() => setTunnels([...tunnels, { ...EMPTY_TUNNEL }])}>{t("editor.addTunnel")}</button>
              )}
            </div>
            {tunnelMode === "own" && tunnels.map((tn, i) => (
              <TunnelRow key={i} value={tn} onChange={(v) => setTunnels(tunnels.map((x, j) => (j === i ? v : x)))}
                action={<button type="button" aria-label={t("common.delete")} className="px-1 text-ink-500 hover:text-red-400"
                  onClick={() => setTunnels(tunnels.filter((_, j) => j !== i))}>×</button>} />
            ))}
          </div>
        )}
        <details className="rounded-md border border-ink-800 px-3 py-2" open={hasOwnLog(s)} data-testid="editor-log">
          <summary className="cursor-pointer select-none text-sm font-medium text-ink-300">{t("logs.section")}</summary>
          <p className="mb-2 mt-1 text-xs text-ink-500">{t("logs.sectionNote")}</p>
          <LogFields value={log} onChange={setLog} inherit={logInherit(globalLog, nodes, parent)} sample={{
            session: kind === "session" ? name || "rt-01" : "rt-01",
            host: host || (inherited(nodes, parent, "host")?.value as string | undefined) || (isSerial ? serial.port : "10.0.0.1"),
            user: username || (inherited(nodes, parent, "username")?.value as string | undefined) || "",
            port: isSerial ? null : port ? Number(port) : ((inherited(nodes, parent, "port")?.value as number | undefined) ?? (effProtocol === "telnet" ? 23 : 22)),
            protocol: effProtocol,
            folders: [...ancestors(nodes, parent).reverse().map((a) => a.name), ...(kind === "folder" && name ? [name] : [])],
          }} />
        </details>
        <Label text={t("editor.notes")}><textarea className={`${input} h-14`} value={notes} onChange={(e) => setNotes(e.target.value)} /></Label>
        {error && <p className="text-sm text-red-400">{error}</p>}
        <div className="flex justify-end gap-2">
          <button type="button" className={btn} onClick={onClose}>{t("common.cancel")}</button>
          <button type="submit" className={btnPrimary}>{t("common.save")}</button>
        </div>
      </form>
    </Modal>
  );
}
