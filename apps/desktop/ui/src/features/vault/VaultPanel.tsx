import { useCallback, useEffect, useState, type FormEvent } from "react";
import { Label, Modal, btn, btnDanger, btnPrimary, field, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { knownHostsList, knownHostsRemove, type KnownHost } from "../../ipc/hostKey";
import {
  vaultAdd, vaultChangeMaster, vaultDelete, vaultExport, vaultImport, vaultImportInspect, vaultList,
  vaultLock, vaultPublicKey, vaultSetCertificate, vaultStatus, type CredentialMeta, type NewSecret,
} from "../../ipc/vault";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Download, Upload } from "lucide-react";
import { useDialogs } from "../dialogs/Dialogs";
import { useI18n, useT } from "../../i18n";
import { errorText } from "../../i18n/errors";

type Mode = "password" | "keyPaste" | "keyFile" | "generate";

/** Bóveda (credenciales) y llaves de host conocidas. */
export function VaultPanel({ onClose, onChanged }: { onClose: () => void; onChanged: () => void }) {
  const { t, lang } = useI18n();
  const dialogs = useDialogs();
  const [tab, setTab] = useState<"vault" | "hosts">("vault");
  const [unlocked, setUnlocked] = useState<boolean | null>(null);
  const [items, setItems] = useState<CredentialMeta[]>([]);
  const [hosts, setHosts] = useState<KnownHost[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [publicKey, setPublicKey] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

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
    setInfo(null);
    try {
      await f();
      await refresh();
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    }
  };

  const unlock = async () => {
    if (await dialogs.unlockVault()) await refresh();
  };

  const changeMaster = async () => {
    const title = t("vault.changeMaster");
    const current = await dialogs.prompt({ title, label: t("vault.currentMaster"), secret: true });
    if (current === null) return;
    const next = await dialogs.prompt({ title, label: t("vault.newMaster"), secret: true });
    if (next === null) return;
    const again = await dialogs.prompt({ title, label: t("vault.repeatNew"), secret: true });
    if (again !== next) return setError(t("vault.newMismatch"));
    await run(() => vaultChangeMaster(current, next));
  };

  // Las pruebas E2E no pueden pulsar el diálogo nativo de archivos: dan la ruta por aquí.
  const pickPath = async (kind: "save" | "open"): Promise<string | null> => {
    const w = window as unknown as { __termxNextPath?: string };
    if ((import.meta.env.DEV || import.meta.env.VITE_TERMX_E2E) && w.__termxNextPath) {
      const p = w.__termxNextPath;
      delete w.__termxNextPath;
      return p;
    }
    const filters = [{ name: "TermX", extensions: ["termx-vault"] }];
    const r = kind === "save"
      ? await saveDialog({ defaultPath: "termx-boveda.termx-vault", filters })
      : await openDialog({ multiple: false, directory: false, filters });
    return typeof r === "string" ? r : null;
  };

  const exportVault = async () => {
    const path = await pickPath("save");
    if (!path) return;
    const title = t("vault.exportTitle");
    const pass = await dialogs.prompt({ title, label: t("vault.exportPass"), secret: true });
    if (pass === null) return;
    const again = await dialogs.prompt({ title, label: t("vault.exportPassRepeat"), secret: true });
    if (again !== pass) return setError(t("vault.mismatch"));
    setBusy(true);
    await run(async () => setInfo(t("vault.exported", { n: await vaultExport(path, pass), path })));
    setBusy(false);
  };

  const importVault = async () => {
    const path = await pickPath("open");
    if (!path) return;
    try {
      const h = await vaultImportInspect(path);
      const when = new Date(h.exportedAt * 1000).toLocaleString(lang);
      const pass = await dialogs.prompt({
        title: t("vault.importTitle"), label: t("vault.importPass", { n: h.count, date: when }), secret: true,
      });
      if (pass === null) return;
      setBusy(true);
      await run(async () => {
        const r = await vaultImport(path, pass);
        setInfo(t("vault.imported", { added: r.added, updated: r.updated, unchanged: r.unchanged }));
      });
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal title={t("vault.panelTitle")} onClose={onClose} wide>
      <div className="mb-3 flex gap-2 border-b border-ink-800 text-sm">
        {(["vault", "hosts"] as const).map((k) => (
          <button key={k} onClick={() => setTab(k)}
            className={`px-2 pb-2 ${tab === k ? "border-b-2 border-brand-500 text-ink-100" : "text-ink-400"}`}>
            {k === "vault" ? t("vault.tabCredentials") : t("vault.tabHosts", { n: hosts.length })}
          </button>
        ))}
      </div>
      {error && <p className="mb-2 text-sm text-red-400">{error}</p>}
      {info && <p className="mb-2 text-sm text-emerald-400" data-testid="vault-info">{info}</p>}
      {busy && <p className="mb-2 text-sm text-ink-400">{t("vault.deriving")}</p>}

      {tab === "vault" && unlocked === false && (
        <div className="space-y-3 text-sm">
          <p className="text-ink-300">{t("vault.locked")}</p>
          <button className={btnPrimary} onClick={unlock}>{t("vault.unlockOrCreate")}</button>
        </div>
      )}

      {tab === "vault" && unlocked && (
        <div className="space-y-4">
          <table className="w-full text-sm">
            <thead className="text-left text-xs text-ink-500">
              <tr><th className="pb-1">{t("vault.colLabel")}</th><th>{t("vault.colKind")}</th><th>{t("vault.colUser")}</th><th>{t("vault.colDetail")}</th><th /></tr>
            </thead>
            <tbody>
              {items.length === 0 && (
                <tr><td colSpan={5} className="py-2 text-ink-500">{t("vault.empty")}</td></tr>
              )}
              {items.map((c) => (
                <tr key={c.id} className="border-t border-ink-800">
                  <td className="py-1.5">{c.label}</td>
                  <td>{c.kind === "password" ? t("vault.kindPassword") : t("vault.kindKey")}
                    {c.certificate && <span className="block text-xs text-ink-500">{t("access.certBadge")}</span>}</td>
                  <td className="text-ink-400">{c.username ?? "—"}</td>
                  <td className="max-w-[14rem] truncate font-mono text-xs text-ink-500" title={c.note ?? ""}>{c.note ?? ""}</td>
                  <td className="space-x-2 whitespace-nowrap text-right">
                    {c.kind === "private_key" && (
                      <button className="text-xs text-brand-400 hover:underline"
                        onClick={() => run(async () => setPublicKey(await vaultPublicKey(c.id)))}>{t("vault.publicKey")}</button>
                    )}
                    {c.kind === "private_key" && (
                      <button className="text-xs text-brand-400 hover:underline" onClick={async () => {
                        const text = await dialogs.prompt({ title: t("access.certTitle", { label: c.label }), label: t("access.certLabel") });
                        if (text !== null) await run(() => vaultSetCertificate(c.id, text.trim() || null));
                      }}>{t("access.certButton")}</button>
                    )}
                    <button className="text-xs text-red-400 hover:underline"
                      onClick={async () => {
                        if (await dialogs.confirm(t("vault.deleteTitle"), t("vault.deleteConfirm", { label: c.label })))
                          await run(() => vaultDelete(c.id));
                      }}>{t("common.delete")}</button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {publicKey && (
            <div className="space-y-1">
              <p className="text-xs text-ink-400">{t("vault.copyPublic")}</p>
              <textarea readOnly className={`${input} h-16 font-mono text-xs`} value={publicKey}
                onFocus={(e) => e.currentTarget.select()} />
            </div>
          )}
          <AddCredential onAdd={(label, username, secret) => run(async () => {
            const saved = await vaultAdd(label, username, secret);
            setPublicKey(saved.publicKey);
          })} />
          <div className="flex flex-wrap justify-between gap-2 border-t border-ink-800 pt-3">
            <span className="flex flex-wrap gap-2">
              <button className={btn} onClick={changeMaster}>{t("vault.changeMaster")}</button>
              <button className={btn} onClick={exportVault} disabled={busy} title={t("vault.exportHint")}>
                <Upload size={14} aria-hidden />{t("vault.export")}</button>
              <button className={btn} onClick={importVault} disabled={busy} title={t("vault.importHint")}>
                <Download size={14} aria-hidden />{t("vault.import")}</button>
            </span>
            <button className={btnDanger} onClick={() => run(vaultLock)}>{t("vault.lock")}</button>
          </div>
        </div>
      )}

      {tab === "hosts" && (
        <table className="w-full text-sm">
          <thead className="text-left text-xs text-ink-500">
            <tr><th className="pb-1">{t("vault.colHost")}</th><th>{t("vault.colKind")}</th><th>{t("vault.colFingerprint")}</th><th /></tr>
          </thead>
          <tbody>
            {hosts.length === 0 && (
              <tr><td colSpan={4} className="py-2 text-ink-500">{t("vault.noHosts")}</td></tr>
            )}
            {hosts.map((h) => (
              <tr key={h.line} className="border-t border-ink-800">
                <td className="py-1.5">{h.hosts}</td>
                <td className="text-ink-400">{h.algorithm}</td>
                <td className="font-mono text-xs text-ink-400">{h.fingerprint}</td>
                <td className="text-right">
                  <button className="text-xs text-red-400 hover:underline"
                    onClick={() => run(() => knownHostsRemove(h.line))}>{t("vault.forget")}</button>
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
  const t = useT();
  const [mode, setMode] = useState<Mode>("password");
  const [label, setLabel] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [pem, setPem] = useState("");
  const [path, setPath] = useState("~/.ssh/id_ed25519");
  const [passphrase, setPassphrase] = useState("");
  const [certificate, setCertificate] = useState("");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const secret: NewSecret =
      mode === "password" ? { kind: "password", password }
      : mode === "keyPaste" ? { kind: "privateKey", pem, passphrase, certificate }
      : mode === "keyFile" ? { kind: "privateKey", path, passphrase, certificate }
      : { kind: "generateEd25519" };
    await onAdd(label, username || null, secret);
    setLabel(""); setPassword(""); setPem(""); setPassphrase(""); setCertificate("");
  };

  return (
    <form onSubmit={submit} className="space-y-2 rounded-md border border-ink-800 p-3">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium">{t("vault.addTitle")}</h3>
        <select className={field} value={mode} onChange={(e) => setMode(e.target.value as Mode)}>
          <option value="password">{t("vault.modePassword")}</option>
          <option value="keyPaste">{t("vault.modeKeyPaste")}</option>
          <option value="keyFile">{t("vault.modeKeyFile")}</option>
          <option value="generate">{t("vault.modeGenerate")}</option>
        </select>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <Label text={t("vault.label")}><input className={input} required value={label} onChange={(e) => setLabel(e.target.value)} placeholder={t("vault.labelExample")} /></Label>
        <Label text={t("vault.userOptional")}><input className={input} value={username} onChange={(e) => setUsername(e.target.value)} placeholder="netops" /></Label>
      </div>
      {mode === "password" && (
        <Label text={t("vault.password")}><input className={input} type="password" required value={password} onChange={(e) => setPassword(e.target.value)} /></Label>
      )}
      {mode === "keyPaste" && (
        <Label text={t("vault.pem")}>
          <textarea className={`${input} h-24 font-mono text-xs`} required value={pem} onChange={(e) => setPem(e.target.value)}
            placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" />
        </Label>
      )}
      {mode === "keyFile" && (
        <Label text={t("vault.filePath")} hint={t("vault.filePathHint")}>
          <input className={input} required value={path} onChange={(e) => setPath(e.target.value)} />
        </Label>
      )}
      {(mode === "keyPaste" || mode === "keyFile") && (
        <Label text={t("vault.passphrase")}><input className={input} type="password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} /></Label>
      )}
      {(mode === "keyPaste" || mode === "keyFile") && (
        <Label text={t("access.certPaste")}>
          <input className={`${input} font-mono text-xs`} value={certificate} onChange={(e) => setCertificate(e.target.value)}
            placeholder="ssh-ed25519-cert-v01@openssh.com AAAA…" spellCheck={false} />
        </Label>
      )}
      {mode === "generate" && (
        <p className="text-xs text-ink-500">{t("vault.generateHelp")}</p>
      )}
      <div className="flex justify-end"><button type="submit" className={btnPrimary}>{t("vault.saveToVault")}</button></div>
    </form>
  );
}
