// Importar sesiones en lote: 1) descargar la plantilla, 2) subir el .xlsx o .csv, 3) opciones;
// vista previa con el estado de cada fila e "Importar N". Las carpetas que faltan se crean.
import { useEffect, useMemo, useRef, useState } from "react";
import { Download, FileSpreadsheet } from "lucide-react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Modal, btn, btnPrimary, field } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { sessionsImportRead, sessionsTemplateSave } from "../../ipc/importSessions";
import { profileAdd, profileUpdate, type ProfileNode } from "../../ipc/profiles";
import { vaultList } from "../../ipc/vault";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { VENDORS } from "../profiles/tree";
import { folderPath, parseBatch, rowNotes, rowSettings, type BatchRow } from "./batch";

type DupMode = "skip" | "duplicate" | "update";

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
  const [defFolder, setDefFolder] = useState(base ? "" : t("import.unfiled"));
  const [dup, setDup] = useState<DupMode>("skip");
  const [busy, setBusy] = useState(false);
  const [info, setInfo] = useState<string | null>(null);

  const fail = (e: unknown) => setError(errorText(t, asCmdError(e)));

  const template = async () => {
    const dest = await saveDialog({ defaultPath: "plantilla-sesiones-termx.xlsx", filters: [{ name: "Excel", extensions: ["xlsx"] }] });
    if (!dest) return;
    try { await sessionsTemplateSave(dest); setInfo(t("import.templateSaved", { path: dest })); } catch (e) { fail(e); }
  };

  const pick = async () => {
    const p = await openDialog({ multiple: false, filters: [{ name: t("import.fileFilter"), extensions: ["xlsx", "xls", "ods", "csv", "txt"] }] });
    const path = Array.isArray(p) ? p[0] : p;
    if (path) await loadFile(path);
  };
  const loadFile = async (path: string) => {
    setError(null);
    setInfo(null);
    try {
      const raw = await sessionsImportRead(path);
      const credentials = await vaultList().catch(() => null);
      const existing = nodes.filter((n) => n.kind === "session")
        .map((n) => ({ id: n.id, host: n.settings.host ?? n.settings.serial?.port, protocol: n.settings.protocol }));
      const r = parseBatch(raw, { existing, credentials, vendors: VENDORS });
      if (r.error) { setRows(null); setError(t(r.error as never)); return; }
      setFile(path);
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

  const willImport = useMemo(() => (rows ?? []).filter((r) => r.status === "ready" || (r.status === "exists" && dup !== "skip")), [rows, dup]);

  const run = async () => {
    if (!rows) return;
    setBusy(true);
    setError(null);
    let created = 0, updated = 0;
    try {
      // Carpetas: se buscan por nombre bajo su padre y se crean si faltan.
      const known = nodes.filter((n) => n.kind === "folder").map((n) => ({ id: n.id, parent: n.parent, name: n.name }));
      const ensure = async (path: string[]): Promise<string | null> => {
        let parent: string | null = base?.id ?? null;
        for (const name of path) {
          const hit = known.find((f) => f.parent === parent && f.name.toLowerCase() === name.toLowerCase());
          if (hit) { parent = hit.id; continue; }
          const id = await profileAdd(parent, "folder", name, {});
          known.push({ id, parent, name });
          parent = id;
        }
        return parent;
      };
      for (const row of willImport) {
        const settings = rowSettings(row);
        const notes = rowNotes(row, t("import.tagsLabel"));
        if (row.status === "exists" && dup === "update" && row.existingId) {
          const old = nodes.find((n) => n.id === row.existingId)!;
          await profileUpdate(old.id, row.name || old.name, { ...old.settings, ...Object.fromEntries(Object.entries(settings).filter(([, v]) => v !== undefined)) }, notes || old.notes);
          updated++;
          continue;
        }
        const parent = await ensure(row.folder.length ? row.folder : folderPath(defFolder));
        const name = row.name || row.host;
        const id = await profileAdd(parent, "session", name, settings);
        if (notes) await profileUpdate(id, name, settings, notes);
        created++;
      }
      onDone(created, updated);
    } catch (e) {
      fail(e);
      if (created || updated) onDone(created, updated);
    } finally {
      setBusy(false);
    }
  };

  const counts = {
    ready: rows?.filter((r) => r.status === "ready").length ?? 0,
    exists: rows?.filter((r) => r.status === "exists").length ?? 0,
    error: rows?.filter((r) => r.status === "error").length ?? 0,
  };
  const step = "flex gap-3 rounded-md border border-ink-800 bg-ink-950/40 p-3";
  const num = "grid h-6 w-6 shrink-0 place-items-center rounded-full bg-brand-600 text-xs font-semibold text-white";

  return (
    <Modal title={base ? t("import.titleIn", { folder: base.name }) : t("import.title")} onClose={onClose} wide>
      <div className="space-y-3 text-[13px]" data-testid="import-dialog">
        <div className={step}>
          <span className={num}>1</span>
          <div className="flex-1 space-y-2">
            <p className="text-ink-200">{t("import.step1")}</p>
            <button className={btn} onClick={() => void template()} data-testid="import-template"><Download size={14} aria-hidden />{t("import.downloadTemplate")}</button>
          </div>
        </div>
        <div className={step}>
          <span className={num}>2</span>
          <div className="flex-1 space-y-2">
            <p className="text-ink-200">{t("import.step2")}</p>
            <div className="flex items-center gap-2">
              <button className={btn} onClick={() => void pick()} data-testid="import-pick"><FileSpreadsheet size={14} aria-hidden />{t("import.pick")}</button>
              {file && <span className="truncate font-mono text-xs text-ink-400" title={file}>{file.split(/[\\/]/).pop()}</span>}
            </div>
          </div>
        </div>
        <div className={step}>
          <span className={num}>3</span>
          <div className="grid flex-1 grid-cols-2 gap-3">
            <label className="space-y-1">
              <span className="text-xs text-ink-400">{t("import.defaultFolder")}</span>
              <input className={`${field} w-full`} value={defFolder} onChange={(e) => setDefFolder(e.target.value)} placeholder={base?.name ?? t("import.root")} />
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
            <p className="text-xs text-ink-400">{t("import.summary", counts)}</p>
            <div className="max-h-64 overflow-auto rounded-md border border-ink-800" data-testid="import-preview">
              <table className="w-full text-left text-xs">
                <thead className="sticky top-0 bg-ink-900 text-ink-500">
                  <tr>
                    <th className="px-2 py-1 font-normal">#</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.name")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.host")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.protocol")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.folder")}</th>
                    <th className="px-2 py-1 font-normal">{t("import.col.status")}</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r) => (
                    <tr key={r.line} data-status={r.status} className="border-t border-ink-800/70">
                      <td className="px-2 py-1 text-ink-500">{r.line}</td>
                      <td className="px-2 py-1 text-ink-100">{r.name || <span className="text-ink-500">{t("import.autoName")}</span>}</td>
                      <td className="px-2 py-1 font-mono text-ink-200">{r.host}{r.port ? `:${r.port}` : ""}</td>
                      <td className="px-2 py-1 uppercase text-ink-400">{r.protocol}</td>
                      <td className="px-2 py-1 text-ink-400">{(r.folder.length ? r.folder : folderPath(defFolder)).join(" / ") || (base?.name ?? "—")}</td>
                      <td className={`px-2 py-1 ${r.status === "ready" ? "text-emerald-400" : r.status === "exists" ? "text-amber-400" : "text-red-400"}`}>
                        {r.status === "error" ? t(r.error as never) : t(`import.status.${r.status}`)}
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
          <button className={btnPrimary} disabled={!rows || willImport.length === 0 || busy} onClick={() => void run()} data-testid="import-run">
            {t("import.run", { n: willImport.length })}
          </button>
        </div>
      </div>
    </Modal>
  );
}
