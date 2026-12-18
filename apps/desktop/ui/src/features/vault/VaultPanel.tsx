import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Label, Modal, btn, btnDanger, btnPrimary, field, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { knownHostsList, knownHostsRemove, type KnownHost } from "../../ipc/hostKey";
import {
  vaultAdd, vaultChangeMaster, vaultDelete, vaultList, vaultLock, vaultPublicKey, vaultStatus,
  type CredentialMeta, type NewSecret,
} from "../../ipc/vault";
import { useDialogs } from "../dialogs/Dialogs";

type Mode = "password" | "keyPaste" | "keyFile" | "generate";

/** Bóveda (credenciales) y llaves de host conocidas. */
export function VaultPanel({ onClose, onChanged }: { onClose: () => void; onChanged: () => void }) {
  const dialogs = useDialogs();
  const [tab, setTab] = useState<"vault" | "hosts">("vault");
  const [unlocked, setUnlocked] = useState<boolean | null>(null);
  const [items, setItems] = useState<CredentialMeta[]>([]);
  const [hosts, setHosts] = useState<KnownHost[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [publicKey, setPublicKey] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const s = await vaultStatus();
    setUnlocked(s.unlocked);
    setItems(s.unlocked ? await vaultList() : []);
    setHosts(await knownHostsList());
    onChanged();
  }, [onChanged]);

  useEffect(() => { void refresh(); }, [refresh]);

  const run = async (f: () => Promise<unknown>) => {
    setError(null);
    try {
      await f();
      await refresh();
    } catch (err) {
      setError(asCmdError(err).message);
    }
  };

  const unlock = async () => {
    if (await dialogs.unlockVault()) await refresh();
  };

  const changeMaster = async () => {
    const current = await dialogs.prompt({ title: "Cambiar contraseña maestra", label: "Contraseña actual", secret: true });
    if (current === null) return;
    const next = await dialogs.prompt({ title: "Cambiar contraseña maestra", label: "Nueva contraseña (mín. 8)", secret: true });
    if (next === null) return;
    const again = await dialogs.prompt({ title: "Cambiar contraseña maestra", label: "Repite la nueva contraseña", secret: true });
    if (again !== next) return setError("Las contraseñas nuevas no coinciden");
    await run(() => vaultChangeMaster(current, next));
  };

  return (
    <Modal title="Bóveda y seguridad" onClose={onClose} wide>
      <div className="mb-3 flex gap-2 border-b border-neutral-800 text-sm">
        {(["vault", "hosts"] as const).map((t) => (
          <button key={t} onClick={() => setTab(t)}
            className={`px-2 pb-2 ${tab === t ? "border-b-2 border-sky-500 text-neutral-100" : "text-neutral-400"}`}>
            {t === "vault" ? "Credenciales" : `Llaves de host conocidas (${hosts.length})`}
          </button>
        ))}
      </div>
      {error && <p className="mb-2 text-sm text-red-400">{error}</p>}

      {tab === "vault" && unlocked === false && (
        <div className="space-y-3 text-sm">
          <p className="text-neutral-300">La bóveda está bloqueada.</p>
          <button className={btnPrimary} onClick={unlock}>Desbloquear o crear</button>
        </div>
      )}

      {tab === "vault" && unlocked && (
        <div className="space-y-4">
          <table className="w-full text-sm">
            <thead className="text-left text-xs text-neutral-500">
              <tr><th className="pb-1">Etiqueta</th><th>Tipo</th><th>Usuario</th><th>Detalle</th><th /></tr>
            </thead>
            <tbody>
              {items.length === 0 && (
                <tr><td colSpan={5} className="py-2 text-neutral-500">Sin credenciales todavía.</td></tr>
              )}
              {items.map((c) => (
                <tr key={c.id} className="border-t border-neutral-800">
                  <td className="py-1.5">{c.label}</td>
                  <td>{c.kind === "password" ? "Contraseña" : "Llave"}</td>
                  <td className="text-neutral-400">{c.username ?? "—"}</td>
                  <td className="max-w-[14rem] truncate font-mono text-xs text-neutral-500" title={c.note ?? ""}>{c.note ?? ""}</td>
                  <td className="space-x-2 whitespace-nowrap text-right">
                    {c.kind === "private_key" && (
                      <button className="text-xs text-sky-400 hover:underline"
                        onClick={() => run(async () => setPublicKey(await vaultPublicKey(c.id)))}>Llave pública</button>
                    )}
                    <button className="text-xs text-red-400 hover:underline"
                      onClick={async () => {
                        if (await dialogs.confirm("Borrar credencial", `¿Borrar «${c.label}»? Los perfiles que la usan dejarán de conectar.`))
                          await run(() => vaultDelete(c.id));
                      }}>Borrar</button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {publicKey && (
            <div className="space-y-1">
              <p className="text-xs text-neutral-400">Copia esta línea en <code>~/.ssh/authorized_keys</code> del equipo:</p>
              <textarea readOnly className={`${input} h-16 font-mono text-xs`} value={publicKey}
                onFocus={(e) => e.currentTarget.select()} />
            </div>
          )}
          <AddCredential onAdd={(label, username, secret) => run(async () => {
            const saved = await vaultAdd(label, username, secret);
            setPublicKey(saved.publicKey);
          })} />
          <div className="flex justify-between border-t border-neutral-800 pt-3">
            <button className={btn} onClick={changeMaster}>Cambiar contraseña maestra</button>
            <button className={btnDanger} onClick={() => run(vaultLock)}>Bloquear bóveda</button>
          </div>
        </div>
      )}

      {tab === "hosts" && (
        <table className="w-full text-sm">
          <thead className="text-left text-xs text-neutral-500">
            <tr><th className="pb-1">Host</th><th>Tipo</th><th>Huella</th><th /></tr>
          </thead>
          <tbody>
            {hosts.length === 0 && (
              <tr><td colSpan={4} className="py-2 text-neutral-500">Ninguna llave guardada.</td></tr>
            )}
            {hosts.map((h) => (
              <tr key={h.line} className="border-t border-neutral-800">
                <td className="py-1.5">{h.hosts}</td>
                <td className="text-neutral-400">{h.algorithm}</td>
                <td className="font-mono text-xs text-neutral-400">{h.fingerprint}</td>
                <td className="text-right">
                  <button className="text-xs text-red-400 hover:underline"
                    onClick={() => run(() => knownHostsRemove(h.line))}>Olvidar</button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Modal>
  );
}

function AddCredential({ onAdd }: { onAdd: (label: string, username: string | null, s: NewSecret) => Promise<void> }) {
  const [mode, setMode] = useState<Mode>("password");
  const [label, setLabel] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [pem, setPem] = useState("");
  const [path, setPath] = useState("~/.ssh/id_ed25519");
  const [passphrase, setPassphrase] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const secret: NewSecret =
      mode === "password" ? { kind: "password", password }
      : mode === "keyPaste" ? { kind: "privateKey", pem, passphrase }
      : mode === "keyFile" ? { kind: "privateKey", path, passphrase }
      : { kind: "generateEd25519" };
    await onAdd(label, username || null, secret);
    setLabel(""); setPassword(""); setPem(""); setPassphrase("");
  };

  return (
    <form onSubmit={submit} className="space-y-2 rounded border border-neutral-800 p-3">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium">Añadir credencial</h3>
        <select className={field} value={mode} onChange={(e) => setMode(e.target.value as Mode)}>
          <option value="password">Contraseña</option>
          <option value="keyPaste">Llave privada (pegar)</option>
          <option value="keyFile">Llave privada (archivo)</option>
          <option value="generate">Generar llave Ed25519</option>
        </select>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <Label text="Etiqueta"><input className={input} required value={label} onChange={(e) => setLabel(e.target.value)} placeholder="ACME core" /></Label>
        <Label text="Usuario (opcional)"><input className={input} value={username} onChange={(e) => setUsername(e.target.value)} placeholder="netops" /></Label>
      </div>
      {mode === "password" && (
        <Label text="Contraseña"><input className={input} type="password" required value={password} onChange={(e) => setPassword(e.target.value)} /></Label>
      )}
      {mode === "keyPaste" && (
        <Label text="Llave privada (OpenSSH o PEM)">
          <textarea className={`${input} h-24 font-mono text-xs`} required value={pem} onChange={(e) => setPem(e.target.value)}
            placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" />
        </Label>
      )}
      {mode === "keyFile" && (
        <Label text="Ruta del archivo" hint="Se copia dentro de la bóveda; el archivo original no se toca.">
          <input className={input} required value={path} onChange={(e) => setPath(e.target.value)} />
        </Label>
      )}
      {(mode === "keyPaste" || mode === "keyFile") && (
        <Label text="Passphrase (si la llave la tiene)"><input className={input} type="password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} /></Label>
      )}
      {mode === "generate" && (
        <p className="text-xs text-neutral-500">Se crea una llave Ed25519 nueva dentro de la bóveda y se muestra su llave pública para copiarla al equipo.</p>
      )}
      <div className="flex justify-end"><button type="submit" className={btnPrimary}>Guardar en la bóveda</button></div>
    </form>
  );
}
