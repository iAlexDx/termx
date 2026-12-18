import { X } from "lucide-react";
// Panel SFTP lateral: explora el servidor de la pestaña enfocada sobre su misma conexión SSH.
// Arrastrar archivos del sistema al panel los sube a la carpeta abierta; arrastrar una fila
// sobre una carpeta la mueve allí.
import { useCallback, useEffect, useRef, useState, type DragEvent } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { asCmdError } from "../../ipc/error";
import {
  defaultDownloadDir, joinRemote, parentRemote, sftpDownload, sftpHome, sftpList, sftpMkdir,
  sftpRemove, sftpRename, sftpUpload, transferCancel, type Entry, type Listing, type Progress,
  type TransferEvent,
} from "../../ipc/sftp";
import type { SessionId } from "../../ipc/session";
import { formatBytes } from "../../components/ui";
import { useDialogs } from "../dialogs/Dialogs";
import { useI18n } from "../../i18n";
import { errorText } from "../../i18n/errors";

interface Transfer {
  id: number;
  dir: "up" | "down";
  label: string;
  progress?: Progress;
  state: "running" | "done" | "failed" | "cancelled";
  detail?: string;
}

interface Props {
  /** Sesión SSH conectada de la pestaña enfocada; `null` si no hay. */
  sessionId: SessionId | null;
  /** La pestaña enfocada no es SSH (Telnet/serie). */
  notSsh: boolean;
  onClose: () => void;
}

const ROW_MIME = "application/x-termx-sftp";
const icon = (e: Entry) => (e.kind === "dir" ? "📁" : e.kind === "link" ? "🔗" : "📄");

export function SftpPanel({ sessionId, notSsh, onClose }: Props) {
  const { t, lang } = useI18n();
  const dialogs = useDialogs();
  const [listing, setListing] = useState<Listing | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [dropping, setDropping] = useState(false);
  const [dragOver, setDragOver] = useState<string | null>(null);
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [downloadDir, setDownloadDir] = useState<string>("");
  const panel = useRef<HTMLDivElement>(null);
  const path = listing?.path ?? null;
  const ctx = useRef({ sessionId, path });
  ctx.current = { sessionId, path };

  const fail = useCallback((e: unknown) => setError(errorText(t, asCmdError(e))), [t]);

  const load = useCallback(async (target: string | null) => {
    if (sessionId === null) return;
    setBusy(true);
    setError(null);
    try {
      const dir = target ?? (await sftpHome(sessionId));
      const l = await sftpList(sessionId, dir);
      if (ctx.current.sessionId !== sessionId) return;
      setListing(l);
      setSelected(null);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }, [sessionId, fail]);

  // Otra pestaña = otro servidor: se empieza en su carpeta de inicio.
  useEffect(() => {
    setListing(null);
    setInfo(null);
    if (sessionId !== null) void load(null);
  }, [sessionId, load]);

  useEffect(() => { defaultDownloadDir().then(setDownloadDir).catch(() => {}); }, []);

  // Un evento puede llegar antes de que `invoke` devuelva el id: se guarda hasta entonces.
  const early = useRef(new Map<number, TransferEvent>());
  const apply = useCallback((x: Transfer, ev: TransferEvent): Transfer => {
    if (ev.type === "progress") return { ...x, progress: ev };
    if (ev.type === "done") return { ...x, state: "done", detail: ev.path };
    return ev.error.code === "cancelled"
      ? { ...x, state: "cancelled" }
      : { ...x, state: "failed", detail: errorText(t, ev.error) };
  }, [t]);

  const onTransfer = useCallback((ev: TransferEvent) => {
    setTransfers((ts) => {
      if (!ts.some((x) => x.id === ev.transferId)) {
        early.current.set(ev.transferId, ev);
        return ts;
      }
      return ts.map((x) => (x.id === ev.transferId ? apply(x, ev) : x));
    });
    // Una subida terminada cambia la carpeta que se está viendo.
    if (ev.type === "done" && ctx.current.path && parentRemote(ev.path) === ctx.current.path) void load(ctx.current.path);
  }, [apply, load]);

  const startTransfer = (dir: Transfer["dir"], label: string, start: Promise<number>) => {
    start
      .then((id) => {
        let item: Transfer = { id, dir, label, state: "running" };
        const ev = early.current.get(id);
        if (ev) { early.current.delete(id); item = apply(item, ev); }
        setTransfers((ts) => [item, ...ts].slice(0, 50));
      })
      .catch(fail);
  };

  const upload = useCallback((paths: string[], remoteDir?: string) => {
    const { sessionId: id, path: here } = ctx.current;
    const dest = remoteDir ?? here;
    if (id === null || !dest || paths.length === 0) return;
    const label = paths.length === 1 ? paths[0].split(/[\\/]/).pop()! : `${paths.length} × ${dest}`;
    startTransfer("up", label, sftpUpload(id, paths, dest, onTransfer));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onTransfer]);

  // Archivos soltados desde el sistema: Tauri los entrega con rutas reales (posición en px físicos).
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let gone = false;
    const inside = (x: number, y: number) => {
      const r = panel.current?.getBoundingClientRect();
      const s = window.devicePixelRatio || 1;
      return !!r && x / s >= r.left && x / s <= r.right && y / s >= r.top && y / s <= r.bottom;
    };
    getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "leave") setDropping(false);
      else if (p.type === "drop") {
        setDropping(false);
        if (inside(p.position.x, p.position.y)) upload(p.paths);
      } else setDropping(inside(p.position.x, p.position.y));
    }).then((u) => { if (gone) u(); else unlisten = u; }).catch(() => {});
    return () => { gone = true; unlisten?.(); };
  }, [upload]);

  // Las pruebas E2E no pueden simular un arrastre del sistema: usan el mismo camino.
  useEffect(() => {
    if (!(import.meta.env.DEV || import.meta.env.VITE_TERMX_E2E)) return;
    const w = window as unknown as { __termxSftpDrop?: (paths: string[]) => void };
    w.__termxSftpDrop = upload;
    return () => { delete w.__termxSftpDrop; };
  }, [upload]);

  const entry = listing?.entries.find((e) => e.name === selected) ?? null;

  const act = async (fn: () => Promise<unknown>, okText?: string) => {
    setError(null);
    try {
      await fn();
      setInfo(okText ?? null);
      await load(path);
    } catch (e) {
      fail(e);
    }
  };

  const newFolder = async () => {
    if (sessionId === null || !path) return;
    const name = await dialogs.prompt({ title: t("sftp.newFolder"), label: t("sftp.newFolderName") });
    if (name) await act(() => sftpMkdir(sessionId, joinRemote(path, name)));
  };

  const rename = async (e: Entry) => {
    if (sessionId === null || !path) return;
    const name = await dialogs.prompt({ title: t("sftp.rename"), label: t("sftp.renameTo"), initial: e.name });
    if (name && name !== e.name) await act(() => sftpRename(sessionId, joinRemote(path, e.name), joinRemote(path, name)));
  };

  const remove = async (e: Entry) => {
    if (sessionId === null || !path) return;
    const msg = e.kind === "dir" ? t("sftp.removeFolderConfirm", { name: e.name }) : t("sftp.removeConfirm", { name: e.name });
    if (await dialogs.confirm(t("sftp.remove"), msg)) await act(() => sftpRemove(sessionId, joinRemote(path, e.name)));
  };

  const download = (e: Entry) => {
    if (sessionId === null || !path || !downloadDir) return;
    startTransfer("down", e.name, sftpDownload(sessionId, joinRemote(path, e.name), downloadDir, onTransfer));
  };

  const pickUpload = async () => {
    const picked = await openDialog({ multiple: true, directory: false });
    if (picked) upload(Array.isArray(picked) ? picked : [picked]);
  };

  const move = async (name: string, destDir: string) => {
    if (sessionId === null || !path) return;
    const from = joinRemote(path, name);
    if (destDir === from || destDir === path) return;
    await act(() => sftpRename(sessionId, from, joinRemote(destDir, name)), t("sftp.movedTo", { path: destDir }));
  };

  const dropTarget = (dest: string) => ({
    onDragOver: (ev: DragEvent) => {
      if (!ev.dataTransfer.types.includes(ROW_MIME)) return;
      ev.preventDefault();
      setDragOver(dest);
    },
    onDragLeave: () => setDragOver((d) => (d === dest ? null : d)),
    onDrop: (ev: DragEvent) => {
      const name = ev.dataTransfer.getData(ROW_MIME);
      setDragOver(null);
      if (name) { ev.preventDefault(); void move(name, dest); }
    },
  });

  const date = new Intl.DateTimeFormat(lang, { dateStyle: "short", timeStyle: "short" });
  const tool = "rounded-md px-1.5 py-0.5 text-ink-400 hover:bg-ink-800 hover:text-ink-100 disabled:opacity-40";
  const ready = sessionId !== null && !!path;

  return (
    <aside ref={panel} aria-label={t("sftp.title")} data-testid="sftp-panel"
      className={`relative flex w-96 shrink-0 flex-col border-l border-ink-800/80 bg-ink-900 text-sm ${dropping ? "ring-2 ring-inset ring-brand-500" : ""}`}>
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-ink-800/80 px-4">
        <span className="font-semibold tracking-tight text-ink-50">{t("sftp.title")}</span>
        <button onClick={onClose} aria-label={t("common.close")} className="grid h-6 w-6 place-items-center rounded-md text-ink-500 transition-colors hover:bg-ink-800 hover:text-ink-100"><X size={15} aria-hidden /></button>
      </div>

      {sessionId === null ? (
        <p className="p-3 text-ink-500">{notSsh ? t("sftp.notSsh") : t("sftp.noSession")}</p>
      ) : (
        <>
          <div className="flex items-center gap-0.5 border-b border-ink-800 px-2 py-1">
            <button className={tool} disabled={!ready || path === "/"} title={t("sftp.up")} aria-label={t("sftp.up")}
              onClick={() => path && void load(parentRemote(path))}>↑</button>
            <button className={tool} disabled={sessionId === null} title={t("sftp.home")} aria-label={t("sftp.home")}
              onClick={() => void load(null)}>⌂</button>
            <button className={tool} disabled={!ready} title={t("sftp.refresh")} aria-label={t("sftp.refresh")}
              onClick={() => void load(path)}>⟳</button>
            <button className={tool} disabled={!ready} title={t("sftp.newFolder")} aria-label={t("sftp.newFolder")}
              onClick={() => void newFolder()}>＋📁</button>
            <button className={tool} disabled={!ready} title={t("sftp.upload")} aria-label={t("sftp.upload")}
              onClick={() => void pickUpload()}>⇪</button>
            <span className="mx-1 h-4 w-px bg-ink-800" />
            <button className={tool} disabled={!entry || entry.kind === "dir"} aria-label={t("sftp.download")}
              title={downloadDir ? `${t("sftp.download")} · ${t("sftp.downloadTo", { dir: downloadDir })}` : t("sftp.download")}
              onClick={() => entry && download(entry)}>⇩</button>
            <button className={tool} disabled={!entry} title={t("sftp.rename")} aria-label={t("sftp.rename")}
              onClick={() => entry && void rename(entry)}>✎</button>
            <button className={tool} disabled={!entry} title={t("sftp.remove")} aria-label={t("sftp.remove")}
              onClick={() => entry && void remove(entry)}>🗑</button>
          </div>
          <div className="truncate border-b border-ink-800 px-3 py-1 font-mono text-xs text-ink-400" title={path ?? ""}
            data-testid="sftp-path">
            {busy && <span className="mr-1 animate-pulse text-brand-400">●</span>}{path ?? "…"}
          </div>
          {error && <p role="alert" className="border-b border-ink-800 px-3 py-1 text-xs text-red-400">{error}</p>}
          {info && !error && <p className="border-b border-ink-800 px-3 py-1 text-xs text-emerald-400">{info}</p>}

          <div className="min-h-0 flex-1 overflow-auto">
            <table className="w-full table-fixed text-left">
              <thead className="sticky top-0 bg-ink-900 text-xs text-ink-500">
                <tr>
                  <th className="px-3 py-1 font-normal">{t("sftp.colName")}</th>
                  <th className="w-20 px-2 py-1 text-right font-normal">{t("sftp.colSize")}</th>
                  <th className="w-28 px-2 py-1 font-normal">{t("sftp.colModified")}</th>
                </tr>
              </thead>
              <tbody>
                {path && path !== "/" && (
                  <tr {...dropTarget(parentRemote(path))} onDoubleClick={() => void load(parentRemote(path))}
                    className={`cursor-default text-ink-500 ${dragOver === parentRemote(path) ? "bg-brand-900/50" : ""}`}>
                    <td className="px-3 py-0.5" colSpan={3}>📁 ..</td>
                  </tr>
                )}
                {listing?.entries.map((e) => {
                  const full = path ? joinRemote(path, e.name) : e.name;
                  return (
                    <tr key={e.name} draggable data-entry={e.name}
                      onDragStart={(ev) => { ev.dataTransfer.setData(ROW_MIME, e.name); ev.dataTransfer.effectAllowed = "move"; }}
                      {...(e.kind === "dir" ? dropTarget(full) : {})}
                      onClick={() => setSelected(e.name)}
                      onDoubleClick={() => (e.kind === "dir" ? void load(full) : download(e))}
                      className={`cursor-default ${selected === e.name ? "bg-brand-900/40" : "hover:bg-ink-800/60"} ${dragOver === full ? "bg-brand-900/60" : ""}`}>
                      <td className="truncate px-3 py-0.5" title={e.name}>{icon(e)} {e.name}</td>
                      <td className="px-2 py-0.5 text-right text-xs text-ink-400">{e.kind === "dir" ? "" : formatBytes(e.size)}</td>
                      <td className="truncate px-2 py-0.5 text-xs text-ink-500">{e.modified ? date.format(e.modified * 1000) : ""}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {listing && listing.entries.length === 0 && <p className="px-3 py-2 text-ink-500">{t("sftp.empty")}</p>}
          </div>

          {transfers.length > 0 && <Transfers items={transfers} onClear={() => setTransfers((ts) => ts.filter((x) => x.state === "running"))} />}
          {dropping && path && (
            <div className="pointer-events-none absolute inset-x-3 bottom-3 rounded-md bg-brand-700/90 px-3 py-2 text-center text-xs font-medium">
              {t("sftp.dropHere", { path })}
            </div>
          )}
        </>
      )}
    </aside>
  );
}

function Transfers({ items, onClear }: { items: Transfer[]; onClear: () => void }) {
  const { t } = useI18n();
  return (
    <div className="max-h-48 overflow-auto border-t border-ink-800 px-3 py-2 text-xs" data-testid="sftp-transfers">
      <div className="mb-1 flex items-center justify-between text-ink-500">
        <span>{t("sftp.transfers")}</span>
        <button onClick={onClear} className="hover:text-ink-200">{t("sftp.clear")}</button>
      </div>
      {items.map((x) => {
        const p = x.progress;
        const pct = p && p.total > 0 ? Math.min(100, Math.round((p.done / p.total) * 100)) : x.state === "done" ? 100 : 0;
        return (
          <div key={x.id} className="mb-1.5" data-state={x.state}>
            <div className="flex items-center gap-2">
              <span className="text-ink-500">{x.dir === "up" ? t("sftp.up_") : t("sftp.down_")}</span>
              <span className="min-w-0 flex-1 truncate" title={x.label}>{x.label}</span>
              {x.state === "running" && (
                <button onClick={() => void transferCancel(x.id)} className="text-ink-500 hover:text-red-400">{t("sftp.cancel")}</button>
              )}
            </div>
            {x.state === "running" && (
              <>
                <div className="mt-0.5 h-1 rounded-md bg-ink-800"><div className="h-1 rounded-md bg-brand-500" style={{ width: `${pct}%` }} /></div>
                {p && (
                  <div className="text-ink-500">
                    {formatBytes(p.done)} / {formatBytes(p.total)}
                    {p.filesTotal > 1 ? ` · ${t("sftp.files", { done: p.filesDone, total: p.filesTotal })}` : ""}
                  </div>
                )}
              </>
            )}
            {x.state === "done" && <div className="truncate text-emerald-400" title={x.detail}>{t("sftp.done", { path: x.detail ?? "" })}</div>}
            {x.state === "failed" && <div className="text-red-400">{t("sftp.failed", { error: x.detail ?? "" })}</div>}
            {x.state === "cancelled" && <div className="text-ink-500">{t("sftp.cancelled")}</div>}
          </div>
        );
      })}
    </div>
  );
}
