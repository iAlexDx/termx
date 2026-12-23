// Importar sesiones en lote: 1) otro cliente encontrado en este equipo, un archivo o una carpeta
// (o la plantilla de Excel), 2) opciones; vista previa con casillas, avisos e "Importar N".
import { useEffect, useMemo, useRef, useState } from "react";
import { Download, FileUp, FolderOpen, MonitorCheck } from "lucide-react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Modal, btn, btnPrimary, field } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  profilesImport, sessionsImportDetect, sessionsImportRead, sessionsTemplateSave,
  type FoundClient, type ImportSource,
} from "../../ipc/importSessions";
import type { ProfileNode } from "../../ipc/profiles";
import { vaultList } from "../../ipc/vault";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { VENDORS } from "../profiles/tree";
import { folderPath, parseBatch, type BatchRow } from "./batch";
import { clientRows, planImport, type DupMode } from "./client";

const HELP: ImportSource[] = ["sshConfig", "putty", "mobaXterm", "secureCrt"];

interface Props {
  nodes: ProfileNode[];
  /** Carpeta desde la que se abrió ("Importar sesiones aquí…"); `null` = raíz del árbol. */
  base: ProfileNode | null;
  onClose: () => void;
  onDone: (created: number, updated: number) => void;
}

export function ImportDialog({ nodes, base, onClose, onDone }: Props) {
  const t = useT();
  const [file, setFile] = useState<string | null>(null);
  const [rows, setRows] = useState<BatchRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** `null` = el usuario no la ha tocado: depende de lo que se abra. */
  const [folderInput, setFolderInput] = useState<string | null>(null);
  const [source, setSource] = useState<ImportSource | null>(null);
  const [skipped, setSkipped] = useState<{ kind: string; count: number }[]>([]);
  const [found, setFound] = useState<FoundClient[]>([]);
  const [off, setOff] = useState<ReadonlySet<number>>(new Set());
  const [dup, setDup] = useState<DupMode>("skip");
  const [busy, setBusy] = useState(false);
  const [info, setInfo] = useState<string | null>(null);

  const defFolder = folderInput ?? (base ? "" : source ? t(`import.source.${source}`) : t("import.unfiled"));

  useEffect(() => { sessionsImportDetect().then(setFound, () => setFound([])); }, []);

  const fail = (e: unknown) => setError(errorText(t, asCmdError(e)));

  const template = async () => {
    const dest = await saveDialog({ defaultPath: "plantilla-sesiones-termx.xlsx", filters: [{ name: "Excel", extensions: ["xlsx"] }] });
    if (!dest) return;
    try { await sessionsTemplateSave(dest); setInfo(t("import.templateSaved", { path: dest })); } catch (e) { fail(e); }
  };

  const pick = async () => {
    const p = await openDialog({ multiple: false, filters: [
      // `~/.ssh/config` no tiene extensión: el primer filtro debe dejarlo ver.
      { name: t("import.allFiles"), extensions: ["*"] },
      { name: t("import.fileFilter"), extensions: ["xlsx", "xls", "ods", "csv", "txt", "reg", "mxtsessions", "ini", "xml"] },
    ] });
    const path = Array.isArray(p) ? p[0] : p;
    if (path) await loadFile(path);
  };
  const pickFolder = async () => {
    const p = await openDialog({ directory: true, multiple: false });
    if (typeof p === "string") await loadFile(p);
  };
  const loadFile = async (path: string) => {
    setError(null);
    setInfo(null);
    try {
      const read = await sessionsImportRead(path);
      setRows(null);
      setFile(path);
      setOff(new Set());
      setSource(read.kind === "client" ? read.source : null);
      setSkipped(read.kind === "client" ? read.skipped : []);
      if (read.kind === "client") { setRows(clientRows(read.sessions, nodes)); return; }
      const credentials = await vaultList().catch(() => null);
      const existing = nodes.filter((n) => n.kind === "session")
        .map((n) => ({ id: n.id, host: n.settings.host ?? n.settings.serial?.port, protocol: n.settings.protocol }));
      const r = parseBatch(read.rows, { existing, credentials, vendors: VENDORS });
      if (r.error) { setError(t(r.error as never)); return; }
      setRows(r.rows);
    } catch (e) { fail(e); }
  };

  // Las pruebas E2E no pueden usar el diálogo nativo de archivos: cargan la ruta por aquí.
  const loadRef = useRef(loadFile);
  loadRef.current = loadFile;
  useEffect(() => {
    if (!(import.meta.env.DEV || import.meta.env.VITE_TERMX_E2E)) return;
    const w = window as unknown as { __termxImportFile?: (p: string) => Promise<void> };
    w.__termxImportFile = (p) => loadRef.current(p);
    return () => { delete w.__termxImportFile; };
  }, []);

  const warnText = (r: BatchRow) => (r.warnings ?? []).map((w) => t(`import.warn.${w.code}` as never, { detail: w.detail })).join(" · ");
  const plan = useMemo(() => planImport(rows ?? [], {
    dup, off, nodes, defFolder,
    gatewaysFolder: t("import.gateways"),
    tagsLabel: t("import.tagsLabel"),
    warningsNote: (r) => t("import.warnNote", { list: warnText(r) }),
  }), [rows, dup, off, nodes, defFolder, t]);

  const toggle = (i: number) => setOff((prev) => {
    const next = new Set(prev);
    if (!next.delete(i)) next.add(i);
    return next;
  });

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      const [created, updated] = await profilesImport(base?.id ?? null, plan.items);
      onDone(created, updated);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  const counts = {
    ready: rows?.filter((r) => r.status === "ready").length ?? 0,
    exists: rows?.filter((r) => r.status === "exists").length ?? 0,
    error: rows?.filter((r) => r.status === "error").length ?? 0,
  };
  const warned = rows?.filter((r) => r.warnings?.length).length ?? 0;
  const folderOf = (r: BatchRow) => (r.gateway ? [t("import.gateways")] : r.folder.length ? r.folder : folderPath(defFolder)).join(" / ") || (base?.name ?? "—");
  const step = "flex gap-3 rounded-md border border-ink-800 bg-ink-950/40 p-3";
  const num = "grid h-6 w-6 shrink-0 place-items-center rounded-full bg-brand-600 text-xs font-semibold text-white";

  return (
    <Modal title={base ? t("import.titleIn", { folder: base.name }) : t("import.title")} onClose={onClose} wide>
      <div className="space-y-3 text-[13px]" data-testid="import-dialog">
        <div className={step}>
          <span className={num}>1</span>
          <div className="min-w-0 flex-1 space-y-2">
            <p className="text-ink-200">{t("import.step1")}</p>
            {found.length > 0 && (
              <div className="flex flex-wrap gap-2" data-testid="import-found">
                {found.map((f) => (
                  <button key={f.path} className={btnPrimary} title={f.path.startsWith("registry:") ? undefined : f.path}
                    data-source={f.source} onClick={() => void loadFile(f.path)}>
                    <MonitorCheck size={14} aria-hidden />{t("import.foundItem", { name: t(`import.source.${f.source}`), n: f.count })}
                  </button>
                ))}
              </div>
            )}
            <div className="flex flex-wrap items-center gap-2">
              <button className={btn} onClick={() => void pick()} data-testid="import-pick"><FileUp size={14} aria-hidden />{t("import.pick")}</button>
              <button className={btn} onClick={() => void pickFolder()} data-testid="import-pick-folder"><FolderOpen size={14} aria-hidden />{t("import.pickFolder")}</button>
              <button className={btn} onClick={() => void template()} data-testid="import-template"><Download size={14} aria-hidden />{t("import.downloadTemplate")}</button>
              {file && <span className="min-w-0 truncate font-mono text-xs text-ink-400" title={file}>{source === "putty" && file.startsWith("registry:") ? "PuTTY" : file.split(/[\\/]/).pop()}</span>}
            </div>
            <details className="text-xs text-ink-400">
              <summary className="cursor-pointer select-none hover:text-ink-200">{t("import.helpTitle")}</summary>
              <ul className="mt-1.5 space-y-1">
                {HELP.map((h) => <li key={h}><span className="text-ink-200">{t(`import.source.${h}`)}:</span> {t(`import.help.${h}`)}</li>)}
                <li><span className="text-ink-200">Excel / CSV:</span> {t("import.help.sheet")}</li>
              </ul>
            </details>
            <p className="text-xs text-ink-500">{t("import.noPasswords")}</p>
          </div>
        </div>
        <div className={step}>
          <span className={num}>2</span>
          <div className="grid flex-1 grid-cols-2 gap-3">
            <label className="space-y-1">
              <span className="text-xs text-ink-400">{t("import.defaultFolder")}</span>
              <input className={`${field} w-full`} value={defFolder} onChange={(e) => setFolderInput(e.target.value)} placeholder={base?.name ?? t("import.root")} />
            </label>
            <label className="space-y-1">
              <span className="text-xs text-ink-400">{t("import.dupLabel")}</span>
              <select className={`${field} w-full`} value={dup} onChange={(e) => setDup(e.target.value as DupMode)} data-testid="import-dup">
                <option value="skip">{t("import.dup.skip")}</option>
                <option value="duplicate">{t("import.dup.duplicate")}</option>
                <option value="update">{t("import.dup.update")}</option>
              </select>
            </label>
          </div>
        </div>

        {info && <p className="text-xs text-emerald-400">{info}</p>}
        {error && <p role="alert" className="text-xs text-red-400">{error}</p>}

        {rows && (
          <div className="space-y-2">
            <p className="text-xs text-ink-400">{t("import.summary", counts)}
              {warned > 0 && <span className="text-amber-400"> · {t("import.warned", { n: warned })}</span>}
              {skipped.length > 0 && <span> · {t("import.skipped", { list: skipped.map((k) => `${k.count} ${k.kind}`).join(", ") })}</span>}
            </p>
            <div className="max-h-64 overflow-auto rounded-md border border-ink-800" data-testid="import-preview">
              <table className="w-full text-left text-xs">
                <thead className="sticky top-0 bg-ink-900 text-ink-500">
                  <tr>
                    <th className="px-2 py-1 font-normal">
                      <input type="checkbox" aria-label={t("import.all")} data-testid="import-all"
                        checked={off.size === 0} onChange={() => setOff(off.size ? new Set() : new Set(rows.map((_, i) => i)))} />
                    </th>
                    <th className="px-2 py-1 font-normal">#</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.name")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.host")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.protocol")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.folder")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.status")}</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r, i) => (
                    <tr key={r.line} data-status={r.status} className="border-t border-ink-800/70 align-top">
                      <td className="px-2 py-1">
                        <input type="checkbox" aria-label={r.name || r.host} checked={plan.included.has(i)}
                          disabled={r.status === "error" || (r.status === "exists" && dup === "skip") || (plan.required.has(i) && off.has(i))}
                          title={plan.required.has(i) ? t("import.required") : undefined} onChange={() => toggle(i)} />
                      </td>
                      <td className="px-2 py-1 text-ink-500">{r.line}</td>
                      <td className="min-w-36 px-2 py-1 text-ink-100">
                        {r.name || <span className="text-ink-500">{t("import.autoName")}</span>}
                        {r.jump !== undefined && <span className="block text-ink-500">{t("import.via", { name: rows[r.jump].name })}</span>}
                        {r.settings?.proxy && <span className="block text-ink-500">{t("import.byProxy", { proxy: `${r.settings.proxy.kind === "http" ? "HTTP" : "SOCKS5"} ${r.settings.proxy.host}:${r.settings.proxy.port}` })}</span>}
                        {r.settings?.auth?.kind === "agent" && <span className="block text-ink-500">{t("import.byAgent")}</span>}
                      </td>
                      <td className="px-2 py-1 font-mono text-ink-200">{r.host}{r.port ? `:${r.port}` : ""}</td>
                      <td className="px-2 py-1 uppercase text-ink-400">{r.protocol}</td>
                      <td className="px-2 py-1 text-ink-400">{folderOf(r)}</td>
                      <td className={`px-2 py-1 ${r.status === "ready" ? "text-emerald-400" : r.status === "exists" ? "text-amber-400" : "text-red-400"}`}>
                        {r.status === "error" ? t(r.error as never) : t(`import.status.${r.status}`)}
                        {!!r.warnings?.length && <span className="block text-amber-400" data-testid="import-warning">{warnText(r)}</span>}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        )}

        <div className="flex justify-end gap-2">
          <button className={btn} onClick={onClose}>{t("common.cancel")}</button>
          <button className={btnPrimary} disabled={!rows || plan.items.length === 0 || busy} onClick={() => void run()} data-testid="import-run">
            {t("import.run", { n: plan.items.length })}
          </button>
        </div>
      </div>
    </Modal>
  );
}
