import { useEffect, useState, type FormEvent } from "react";
import { Label, Modal, btn, btnPrimary, field, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { profileAdd, profileUpdate, type AuthSetting, type ProfileNode, type Settings } from "../../ipc/profiles";
import { vaultList, vaultStatus, type CredentialMeta } from "../../ipc/vault";
import { useDialogs } from "../dialogs/Dialogs";
import type { EditRequest } from "./SessionTree";
import { VENDORS, inherited } from "./tree";

type Tri = "" | "yes" | "no";
type AuthMode = "" | "prompt" | "vault" | "keyFile";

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
  const [legacy, setLegacy] = useState<Tri>(toTri(s.legacyAlgorithms));
  const [vendor, setVendor] = useState(s.device?.vendor ?? "");
  const [force, setForce] = useState(s.device?.force ?? false);
  const [logging, setLogging] = useState<Tri>(toTri(s.logging));
  const [logDir, setLogDir] = useState(s.logDir ?? "");
  const [autoReconnect, setAutoReconnect] = useState<Tri>(toTri(s.autoReconnect));
  const [color, setColor] = useState(s.color ?? "");
  const [keepalive, setKeepalive] = useState(s.keepaliveSecs?.toString() ?? "");
  const [notes, setNotes] = useState(node?.notes ?? "");
  const [creds, setCreds] = useState<CredentialMeta[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const loadCreds = async () => {
    const st = await vaultStatus();
    if (st.unlocked) setCreds(await vaultList());
    else setCreds(null);
  };
  useEffect(() => { void loadCreds(); }, []);

  const inh = <K extends keyof Settings>(k: K, show: (v: NonNullable<Settings[K]>) => string, fallback: string) => {
    const i = inherited(nodes, parent, k);
    return i && i.value !== undefined ? `${show(i.value as NonNullable<Settings[K]>)} (de ${i.from})` : fallback;
  };
  const triLabel = (b: boolean) => (b ? "sí" : "no");
  const credLabel = (id: string) => creds?.find((c) => c.id === id)?.label ?? "credencial de la bóveda";
  const authLabel = (a: AuthSetting) =>
    a.kind === "prompt" ? "preguntar contraseña" : a.kind === "vault" ? credLabel(a.credentialId) : `llave ${a.path}`;

  const build = (): Settings => {
    let auth: AuthSetting | undefined;
    if (authMode === "prompt") auth = { kind: "prompt" };
    if (authMode === "vault" && credentialId) auth = { kind: "vault", credentialId };
    if (authMode === "keyFile") auth = { kind: "keyFile", path: keyPath, passphraseCredentialId: passCred || null };
    const v = VENDORS.find((x) => x.vendor === vendor);
    return {
      host: opt(host),
      port: port ? Number(port) : undefined,
      username: opt(username),
      auth,
      legacyAlgorithms: fromTri(legacy),
      device: v ? { vendor: v.vendor, os: v.os, force } : undefined,
      logging: fromTri(logging),
      logDir: opt(logDir),
      autoReconnect: fromTri(autoReconnect),
      color: opt(color),
      keepaliveSecs: keepalive ? Number(keepalive) : undefined,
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
      setError(asCmdError(err).message);
    }
  };

  const triSelect = (value: Tri, set: (t: Tri) => void, inheritedText: string) => (
    <select className={`${field} w-full`} value={value} onChange={(e) => set(e.target.value as Tri)}>
      <option value="">Heredar: {inheritedText}</option>
      <option value="yes">Sí</option>
      <option value="no">No</option>
    </select>
  );

  const title = node ? `Editar ${kind === "folder" ? "carpeta" : "sesión"}` : kind === "folder" ? "Nueva carpeta" : "Nueva sesión";
  const parentName = parent ? nodes.find((n) => n.id === parent)?.name : null;

  return (
    <Modal title={title} onClose={onClose} wide>
      <form onSubmit={submit} className="space-y-3">
        <p className="text-xs text-neutral-500">
          {parentName ? `Dentro de «${parentName}». ` : "En la raíz. "}
          Los campos vacíos se heredan de las carpetas superiores
          {kind === "folder" ? " y lo que fijes aquí lo heredan las sesiones de dentro." : "."}
        </p>
        <div className="grid grid-cols-3 gap-3">
          <Label text="Nombre"><input className={input} autoFocus required value={name} onChange={(e) => setName(e.target.value)} /></Label>
          <Label text="Host o IP">
            <input className={input} value={host} onChange={(e) => setHost(e.target.value)}
              placeholder={inh("host", (v) => v, kind === "session" ? "obligatorio" : "—")} required={kind === "session" && !inherited(nodes, parent, "host")} />
          </Label>
          <Label text="Puerto">
            <input className={input} type="number" min={1} max={65535} value={port} onChange={(e) => setPort(e.target.value)}
              placeholder={inh("port", (v) => String(v), "22")} />
          </Label>
          <Label text="Usuario">
            <input className={input} value={username} onChange={(e) => setUsername(e.target.value)}
              placeholder={inh("username", (v) => v, "el de la credencial o preguntar")} />
          </Label>
          <Label text="Autenticación">
            <select className={`${field} w-full`} value={authMode} onChange={(e) => setAuthMode(e.target.value as AuthMode)}>
              <option value="">Heredar: {inh("auth", authLabel, "preguntar contraseña")}</option>
              <option value="prompt">Preguntar contraseña al conectar</option>
              <option value="vault">Credencial de la bóveda</option>
              <option value="keyFile">Llave en disco</option>
            </select>
          </Label>
          <Label text="Algoritmos legacy">{triSelect(legacy, setLegacy, inh("legacyAlgorithms", triLabel, "no"))}</Label>
        </div>

        {authMode === "vault" && (
          creds ? (
            <Label text="Credencial">
              <select className={`${field} w-full`} required value={credentialId} onChange={(e) => setCredentialId(e.target.value)}>
                <option value="">Elige una credencial…</option>
                {creds.map((c) => (
                  <option key={c.id} value={c.id}>{c.label} · {c.kind === "password" ? "contraseña" : "llave"}{c.username ? ` · ${c.username}` : ""}</option>
                ))}
              </select>
            </Label>
          ) : (
            <button type="button" className={btn}
              onClick={async () => { if (await dialogs.unlockVault("Desbloquea la bóveda para elegir una credencial.")) await loadCreds(); }}>
              Desbloquear bóveda para elegir credencial
            </button>
          )
        )}
        {authMode === "keyFile" && (
          <div className="grid grid-cols-2 gap-3">
            <Label text="Ruta de la llave"><input className={input} required value={keyPath} onChange={(e) => setKeyPath(e.target.value)} /></Label>
            <Label text="Passphrase (credencial de la bóveda, opcional)">
              <select className={`${field} w-full`} value={passCred} onChange={(e) => setPassCred(e.target.value)}>
                <option value="">Sin passphrase</option>
                {(creds ?? []).filter((c) => c.kind === "password").map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
              </select>
            </Label>
          </div>
        )}

        <div className="grid grid-cols-3 gap-3">
          <Label text="Fabricante (fingerprint manual)">
            <select className={`${field} w-full`} value={vendor} onChange={(e) => setVendor(e.target.value)}>
              <option value="">{`Heredar: ${inh("device", (d) => VENDORS.find((v) => v.vendor === d.vendor)?.label ?? d.vendor, "detección automática")}`}</option>
              {VENDORS.map((v) => <option key={v.vendor} value={v.vendor}>{v.label}</option>)}
            </select>
          </Label>
          <Label text="Log con marcas de tiempo">{triSelect(logging, setLogging, inh("logging", triLabel, "no"))}</Label>
          <Label text="Reconectar si se cae">{triSelect(autoReconnect, setAutoReconnect, inh("autoReconnect", triLabel, "no"))}</Label>
          <Label text="Carpeta de logs">
            <input className={input} value={logDir} onChange={(e) => setLogDir(e.target.value)} placeholder={inh("logDir", (v) => v, "la de TermX")} />
          </Label>
          <Label text="Keepalive (s, 0 = off)">
            <input className={input} type="number" min={0} value={keepalive} onChange={(e) => setKeepalive(e.target.value)}
              placeholder={inh("keepaliveSecs", (v) => String(v), "30")} />
          </Label>
          <Label text="Color de pestaña">
            <div className="flex gap-2">
              <input type="color" className="h-8 w-10 rounded bg-transparent" value={color || "#525252"} onChange={(e) => setColor(e.target.value)} />
              <input className={input} value={color} onChange={(e) => setColor(e.target.value)} placeholder={inh("color", (v) => v, "ninguno")} />
            </div>
          </Label>
        </div>
        {vendor && (
          <label className="flex items-center gap-2 text-sm text-neutral-400">
            <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />
            Forzar el fabricante aunque el prompt diga otra cosa (bastiones, prompts engañosos)
          </label>
        )}
        <Label text="Notas"><textarea className={`${input} h-14`} value={notes} onChange={(e) => setNotes(e.target.value)} /></Label>
        {error && <p className="text-sm text-red-400">{error}</p>}
        <div className="flex justify-end gap-2">
          <button type="button" className={btn} onClick={onClose}>Cancelar</button>
          <button type="submit" className={btnPrimary}>Guardar</button>
        </div>
      </form>
    </Modal>
  );
}
