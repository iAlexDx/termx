// Pestaña "Transferencias": SFTP sin terminal, al estilo FileZilla. Arriba los datos del
// servidor (o un sitio guardado), en medio el equipo local y el remoto, abajo la cola.
// Por dentro abre una sesión SSH normal sin mostrarla y usa el mismo SFTP que el panel lateral.
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { ArrowDownToLine, ArrowUpFromLine, ChevronUp, File, Folder, Home, Link2, Plug, RefreshCw, Unplug } from "lucide-react";
import { btn, btnPrimary, field, formatBytes } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import type { ProfileNode } from "../../ipc/profiles";
import { closeSession, openSession, type Target } from "../../ipc/session";
import {
  joinRemote, localHome, localList, parentRemote, sftpDownload, sftpHome, sftpList, sftpUpload,
  type Entry, type Listing, type TransferEvent,
} from "../../ipc/sftp";
import { useDialogs } from "../dialogs/Dialogs";
import { useI18n } from "../../i18n";
import { errorText } from "../../i18n/errors";

export interface TransferState {
  /** Servidor conectado (título de la pestaña); `null` = sin conectar. */
  connectedTo: string | null;
}

/** Datos con que se abre la pestaña (desde el panel SFTP de una sesión). */
export interface TransferInit { site?: string; host?: string; user?: string; port?: number }

interface Props {
  nodes: ProfileNode[];
  onState: (s: TransferState) => void;
  init?: TransferInit;
  /** Cambia cuando se vuelve a pedir la misma pestaña con otros datos. */
  initN?: number;
}

interface QueueItem {
  id: number;
  dir: "up" | "down";
  name: string;
  done: number;
  total: number;
  state: "running" | "done" | "failed";
  detail?: string;
}

/** Ruta local con el separador del propio SO. */
const joinLocal = (dir: string, name: string) => {
  const sep = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  return dir.endsWith(sep) ? `${dir}${name}` : `${dir}${sep}${name}`;
};
const parentLocal = (path: string) => {
  const p = path.replace(/[\\/]+$/, "");
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  if (i < 0) return path;
  if (i === 0) return "/";
  const parent = p.slice(0, i);
  return /^[A-Za-z]:$/.test(parent) ? `${parent}\\` : parent;
};

export function TransferTab({ nodes, onState, init, initN }: Props) {
  const { t, lang } = useI18n();
  const dialogs = useDialogs();
  const sites = nodes.filter((n) => n.kind === "session" && (n.settings.protocol ?? "ssh") === "ssh");
  const [site, setSite] = useState("");
  const [host, setHost] = useState("");
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [port, setPort] = useState(22);
  const [session, setSession] = useState<{ id: number; name: string } | null>(null);
  const [connecting, setConnecting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [local, setLocal] = useState<Listing | null>(null);
  const [remote, setRemote] = useState<Listing | null>(null);
  const [selLocal, setSelLocal] = useState<string | null>(null);
  const [selRemote, setSelRemote] = useState<string | null>(null);
  const [queue, setQueue] = useState<QueueItem[]>([]);
  const sid = useRef<number | null>(null);
  const here = useRef({ local: "", remote: "" });
  here.current = { local: local?.path ?? "", remote: remote?.path ?? "" };
  const stateCb = useRef(onState);
  stateCb.current = onState;

  const fail = useCallback((e: unknown) => setError(errorText(t, asCmdError(e))), [t]);

  const loadLocal = useCallback(async (path: string | null) => {
    try {
      setLocal(await localList(path ?? (await localHome())));
      setSelLocal(null);
    } catch (e) { fail(e); }
  }, [fail]);
  const loadRemote = useCallback(async (path: string | null) => {
    const id = sid.current;
    if (id === null) return;
    try {
      setRemote(await sftpList(id, path ?? (await sftpHome(id))));
      setSelRemote(null);
    } catch (e) { fail(e); }
  }, [fail]);

  useEffect(() => { void loadLocal(null); }, [loadLocal]);
  // Prellenado: sitio guardado o servidor/usuario/puerto de la sesión desde la que se abrió.
  useEffect(() => {
    if (!init || sid.current !== null) return;
    if (init.site) { pickSite(init.site); return; }
    setSite(""); setHost(init.host ?? ""); setUser(init.user ?? ""); setPort(init.port ?? 22); setPassword("");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [init, initN]);
  // Al cerrar la pestaña se cierra también la sesión SSH oculta.
  useEffect(() => () => { if (sid.current !== null) void closeSession(sid.current); }, []);

  const pickSite = (id: string) => {
    setSite(id);
    const n = sites.find((s) => s.id === id);
    if (n) { setHost(n.settings.host ?? ""); setUser(n.settings.username ?? ""); setPort(n.settings.port ?? 22); setPassword(""); }
  };

  const disconnect = () => {
    if (sid.current !== null) void closeSession(sid.current);
    sid.current = null;
    setSession(null);
    setRemote(null);
    stateCb.current({ connectedTo: null });
  };

  const connect = async (e?: FormEvent) => {
    e?.preventDefault();
    setError(null);
    let target: Target = site
      ? { kind: "profile", id: site, password: password || undefined }
      : { kind: "quick", protocol: "ssh", host: host.trim(), port, user: user.trim(), legacy: false, log: false,
        auth: password ? { kind: "password", password } : undefined };
    const name = site ? (sites.find((s) => s.id === site)?.name ?? host) : host.trim();
    setConnecting(true);
    try {
      for (;;) {
        try {
          // Sin terminal: la salida se descarta; solo interesa el canal SFTP de la conexión.
          const opened = await openSession(target, 80, 24, () => {}, (ev) => {
            if (ev.type === "closed" && sid.current === opened.id) {
              sid.current = null;
              setSession(null);
              setRemote(null);
              setError(t("transfers.lost"));
              stateCb.current({ connectedTo: null });
            }
          });
          sid.current = opened.id;
          setSession({ id: opened.id, name });
          stateCb.current({ connectedTo: name });
          await loadRemote(null);
          return;
        } catch (err) {
          const ce = asCmdError(err);
          if (ce.code === "vaultLocked" && await dialogs.unlockVault(t("terminal.vaultNeeded"))) continue;
          if (ce.code === "needsPassword" || ce.code === "authRejected") {
            const p = await dialogs.prompt({
              title: t("terminal.passwordTitle"),
              label: ce.code === "authRejected" ? t("terminal.passwordRejected") : t("terminal.passwordLabel"), secret: true,
            });
            if (p !== null) {
              target = target.kind === "profile" ? { ...target, password: p } : { ...target, auth: { kind: "password", password: p } };
              continue;
            }
          }
          if (ce.code === "needsUsername" && target.kind === "quick") {
            const u = await dialogs.prompt({ title: t("terminal.usernameTitle"), label: t("terminal.usernameLabel") });
            if (u) { target = { ...target, user: u }; setUser(u); continue; }
          }
          fail(err);
          return;
        }
      }
    } finally {
      setConnecting(false);
    }
  };

  const onEvent = useCallback((ev: TransferEvent) => {
    setQueue((q) => q.map((x) => {
      if (x.id !== ev.transferId) return x;
      if (ev.type === "progress") return { ...x, done: ev.done, total: ev.total };
      if (ev.type === "done") return { ...x, state: "done", done: x.total || 1, total: x.total || 1 };
      return { ...x, state: "failed", detail: errorText(t, ev.error) };
    }));
    if (ev.type === "done") {
      // Lo transferido aparece en la carpeta de destino.
      if (here.current.remote) void loadRemote(here.current.remote);
      if (here.current.local) void loadLocal(here.current.local);
    }
  }, [t, loadRemote, loadLocal]);

  const enqueue = (dir: "up" | "down", name: string, start: Promise<number>) => {
    start.then((id) => setQueue((q) => [{ id, dir, name, done: 0, total: 0, state: "running" as const }, ...q].slice(0, 100))).catch(fail);
  };
  const upload = () => {
    const id = sid.current;
    if (id === null || !local || !remote || !selLocal) return;
    enqueue("up", selLocal, sftpUpload(id, [joinLocal(local.path, selLocal)], remote.path, onEvent));
  };
  const download = () => {
    const id = sid.current;
    if (id === null || !local || !remote || !selRemote) return;
    enqueue("down", selRemote, sftpDownload(id, joinRemote(remote.path, selRemote), local.path, onEvent));
  };

  const connected = session !== null;
  const date = (e: Entry) => (e.modified ? new Date(e.modified * 1000).toLocaleDateString(lang) : "");

  return (
    <div className="flex h-full min-h-0 flex-col bg-ink-950 text-sm" data-testid="transfer-tab">
      <form onSubmit={(e) => void connect(e)} className="flex shrink-0 flex-wrap items-end gap-2.5 border-b border-ink-800/80 bg-ink-900 px-4 py-3">
        <label className="flex flex-col gap-1 text-[11px] text-ink-400">{t("transfers.site")}
          <select className={`${field} w-44`} value={site} disabled={connected} onChange={(e) => pickSite(e.target.value)} data-testid="xfer-site">
            <option value="">{t("transfers.noSite")}</option>
            {sites.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
          </select>
        </label>
        <span className="mb-1.5 rounded-md bg-brand-500/15 px-2 py-1 text-[11px] font-semibold text-brand-200" title={t("transfers.protoHint")}>SFTP</span>
        <label className="flex flex-col gap-1 text-[11px] text-ink-400">{t("transfers.host")}
          <input className={`${field} w-44`} value={host} disabled={connected || !!site} onChange={(e) => setHost(e.target.value)}
            placeholder="10.10.0.1" spellCheck={false} data-testid="xfer-host" />
        </label>
        <label className="flex flex-col gap-1 text-[11px] text-ink-400">{t("transfers.user")}
          <input className={`${field} w-32`} value={user} disabled={connected || !!site} onChange={(e) => setUser(e.target.value)} spellCheck={false} data-testid="xfer-user" />
        </label>
        <label className="flex flex-col gap-1 text-[11px] text-ink-400">{t("transfers.password")}
          <input className={`${field} w-32`} type="password" value={password} disabled={connected} onChange={(e) => setPassword(e.target.value)}
            placeholder={site ? t("transfers.fromSite") : ""} data-testid="xfer-pass" />
        </label>
        <label className="flex flex-col gap-1 text-[11px] text-ink-400">{t("transfers.port")}
          <input className={`${field} w-20`} type="number" min={1} max={65535} value={port} disabled={connected || !!site}
            onChange={(e) => setPort(Number(e.target.value) || 22)} />
        </label>
        {connected ? (
          <button type="button" className={btn} onClick={disconnect} data-testid="xfer-disconnect"><Unplug size={14} aria-hidden />{t("transfers.disconnect")}</button>
        ) : (
          <button type="submit" className={btnPrimary} disabled={connecting || (!site && !host.trim())} data-testid="xfer-connect">
            <Plug size={14} aria-hidden />{connecting ? t("transfers.connecting") : t("transfers.connect")}
          </button>
        )}
        {error && <p className="w-full text-xs text-red-400" data-testid="xfer-error">{error}</p>}
      </form>

      <div className="grid min-h-0 flex-1 grid-cols-2 gap-px bg-ink-800/80">
        <Pane title={t("transfers.local")} path={local?.path ?? ""} testId="xfer-local"
          action={<button className={btnPrimary} disabled={!connected || !selLocal} onClick={upload} data-testid="xfer-upload">
            {t("transfers.upload")}<ArrowUpFromLine size={14} aria-hidden /></button>}
          onUp={() => local && void loadLocal(parentLocal(local.path))} onHome={() => void loadLocal(null)} onRefresh={() => local && void loadLocal(local.path)}>
          <FileList entries={local?.entries ?? []} selected={selLocal} onSelect={setSelLocal} date={date}
            onOpen={(e) => local && void loadLocal(joinLocal(local.path, e.name))} />
        </Pane>
        <Pane title={connected ? t("transfers.remoteOf", { name: session.name }) : t("transfers.remote")} path={remote?.path ?? ""} testId="xfer-remote"
          action={<button className={btnPrimary} disabled={!connected || !selRemote} onClick={download} data-testid="xfer-download">
            <ArrowDownToLine size={14} aria-hidden />{t("transfers.download")}</button>}
          onUp={() => remote && void loadRemote(parentRemote(remote.path))} onHome={() => void loadRemote(null)} onRefresh={() => remote && void loadRemote(remote.path)}
          disabled={!connected}>
          {connected
            ? <FileList entries={remote?.entries ?? []} selected={selRemote} onSelect={setSelRemote} date={date}
              onOpen={(e) => remote && void loadRemote(joinRemote(remote.path, e.name))} />
            : <p className="p-6 text-center text-xs text-ink-500">{t("transfers.notConnected")}</p>}
        </Pane>
      </div>

      <div className="h-36 shrink-0 border-t border-ink-800/80 bg-ink-900" data-testid="xfer-queue">
        <div className="flex h-8 items-center gap-2 border-b border-ink-800/80 px-4 text-[11px] font-semibold uppercase tracking-wider text-ink-500">
          {t("transfers.queue")}<span className="rounded bg-ink-800 px-1.5 text-ink-300">{queue.filter((q) => q.state === "running").length}</span>
        </div>
        <div className="h-28 overflow-auto px-4 py-1.5 text-xs">
          {queue.length === 0 && <span className="text-ink-500">{t("transfers.queueEmpty")}</span>}
          {queue.map((q) => {
            const pct = q.total > 0 ? Math.round((q.done / q.total) * 100) : q.state === "done" ? 100 : 0;
            return (
              <div key={q.id} className="flex items-center gap-3 py-1" data-state={q.state}>
                <span className={q.dir === "up" ? "text-brand-300" : "text-emerald-400"}>{q.dir === "up" ? "↑" : "↓"}</span>
                <span className="w-56 truncate text-ink-200" title={q.detail ?? q.name}>{q.name}</span>
                <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-ink-800">
                  <span className={`block h-full ${q.state === "failed" ? "bg-red-500" : "bg-brand-500"}`} style={{ width: `${pct}%` }} />
                </span>
                <span className="w-28 text-right tabular-nums text-ink-400">
                  {q.state === "failed" ? t("transfers.failed") : q.total ? `${pct}% · ${formatBytes(q.total)}` : `${pct}%`}
                </span>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function Pane({ title, path, action, onUp, onHome, onRefresh, disabled, children, testId }: {
  title: string; path: string; action: ReactNode; onUp: () => void; onHome: () => void; onRefresh: () => void;
  disabled?: boolean; children: ReactNode; testId: string;
}) {
  const t = useI18n().t;
  const tool = "grid h-7 w-7 place-items-center rounded-md text-ink-400 transition-colors hover:bg-ink-800 hover:text-ink-100 disabled:opacity-40";
  return (
    <section aria-label={title} data-testid={testId} className="flex min-h-0 flex-col bg-ink-950">
      <div className="flex h-11 shrink-0 items-center gap-1.5 border-b border-ink-800/80 bg-ink-900/60 px-3">
        <span className="shrink-0 text-[13px] font-semibold text-ink-100">{title}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-ink-500" title={path}>{path}</span>
        <button className={tool} disabled={disabled} onClick={onUp} title={t("sftp.up")} aria-label={t("sftp.up")}><ChevronUp size={15} aria-hidden /></button>
        <button className={tool} disabled={disabled} onClick={onHome} title={t("sftp.home")} aria-label={t("sftp.home")}><Home size={14} aria-hidden /></button>
        <button className={tool} disabled={disabled} onClick={onRefresh} title={t("sftp.refresh")} aria-label={t("sftp.refresh")}><RefreshCw size={13} aria-hidden /></button>
        {action}
      </div>
      <div className="min-h-0 flex-1 overflow-auto">{children}</div>
    </section>
  );
}

function FileList({ entries, selected, onSelect, onOpen, date }: {
  entries: Entry[]; selected: string | null; onSelect: (n: string) => void; onOpen: (e: Entry) => void; date: (e: Entry) => string;
}) {
  return (
    <ul role="listbox" className="py-1 text-[13px]">
      {entries.map((e) => {
        const Icon = e.kind === "dir" ? Folder : e.kind === "link" ? Link2 : File;
        return (
          <li key={e.name} role="option" aria-selected={selected === e.name} data-entry={e.name}
            onClick={() => onSelect(e.name)} onDoubleClick={() => e.kind === "dir" && onOpen(e)}
            className={`flex cursor-default select-none items-center gap-2.5 px-3 py-1 ${selected === e.name ? "bg-brand-500/15 text-ink-50" : "text-ink-200 hover:bg-ink-800/60"}`}>
            <Icon size={14} aria-hidden className={e.kind === "dir" ? "shrink-0 text-brand-400" : "shrink-0 text-ink-500"} />
            <span className="min-w-0 flex-1 truncate">{e.name}</span>
            <span className="w-20 shrink-0 text-right text-xs tabular-nums text-ink-500">{e.kind === "dir" ? "" : formatBytes(e.size)}</span>
            <span className="w-24 shrink-0 text-right text-xs text-ink-500">{date(e)}</span>
          </li>
        );
      })}
    </ul>
  );
}
