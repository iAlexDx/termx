import { shortcutHint } from "../../app/shortcuts";
import { ChevronRight, FileSpreadsheet, Folder, FolderOpen, FolderPlus, MoreHorizontal, Plus, Search, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type DragEvent, type MouseEvent, type ReactNode } from "react";
import { profileDelete, profileDuplicate, profileMove, profileUpdate, type ProfileNode } from "../../ipc/profiles";
import { asCmdError } from "../../ipc/error";
import { Modal, btn, btnDanger } from "../../components/ui";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { VENDOR_BADGES } from "../../app/vendors";
import { useUiSettings } from "../settings/uiSettings";
import { childrenOf } from "./tree";

export type EditRequest =
  | { mode: "new"; kind: "folder" | "session"; parent: string | null }
  | { mode: "edit"; node: ProfileNode };

/** Estado de una sesión guardada según sus pestañas abiertas. Sin entrada = sin abrir. */
export type SessionStatus = "up" | "down";

interface Props {
  nodes: ProfileNode[];
  /** Por id de perfil: verde = conectada, rojo = se cayó con la pestaña abierta. */
  status: Record<string, SessionStatus>;
  /** Fabricante detectado en la última conexión (por id de perfil). */
  vendors: Record<string, string>;
  onConnect: (id: string) => void;
  /** Conecta y abre el panel SFTP bajo la terminal (solo sesiones SSH). */
  onOpenSftp?: (id: string) => void;
  /** Añade la sesión como panel de la pestaña activa. */
  onOpenSplit?: (id: string) => void;
  /** Carpeta: abre todas sus sesiones (y las de sus subcarpetas); `multi` = además Multi-Exec. */
  onConnectAll: (ids: string[], multi: boolean) => void;
  onEdit: (req: EditRequest) => void;
  onChanged: () => void;
  onNotice: (text: string) => void;
  /** Importar sesiones en lote (Excel/CSV) en la raíz o en una carpeta. */
  onImport?: (folder: ProfileNode | null) => void;
  /** Sesiones borradas: se cierran sus pestañas abiertas. */
  onDeleted?: (sessionIds: string[]) => void;
}

interface Menu {
  x: number;
  y: number;
  node: ProfileNode | null;
}

const hostOf = (n: ProfileNode) => n.settings.host ?? n.settings.serial?.port ?? "";

/** Todas las sesiones bajo una carpeta, a cualquier profundidad. */
export function sessionsUnder(nodes: ProfileNode[], folder: string): ProfileNode[] {
  const out: ProfileNode[] = [];
  const walk = (parent: string) => {
    for (const n of childrenOf(nodes, parent)) {
      if (n.kind === "session") out.push(n);
      else walk(n.id);
    }
  };
  walk(folder);
  return out;
}

/** Círculo de estado: verde = conectada, rojo = se cayó con la pestaña abierta, vacío = sin abrir. */
export function StatusDot({ status, title }: { status?: SessionStatus; title?: string }) {
  return (
    <span title={title} data-status={status ?? "off"}
      className={`h-2 w-2 shrink-0 rounded-full ${status === "up" ? "bg-emerald-400" : status === "down" ? "bg-red-500" : "border border-ink-500"}`} />
  );
}

/** Árbol de sesiones: doble clic conecta, arrastrar mueve, clic derecho abre el menú. */
export function SessionTree({ nodes, status, vendors, onConnect, onOpenSftp, onOpenSplit, onConnectAll, onEdit, onChanged, onNotice, onImport, onDeleted }: Props) {
  const t = useT();
  /** Renombrar en la misma fila (F2 o menú): Enter guarda, Esc cancela. */
  const [renaming, setRenaming] = useState<{ id: string; value: string } | null>(null);
  /** Eliminar: diálogo de confirmación (con casilla si es una carpeta con sesiones). */
  const [deleting, setDeleting] = useState<ProfileNode | null>(null);
  const [deleteAck, setDeleteAck] = useState(false);
  const renameInput = useRef<HTMLInputElement>(null);
  useEffect(() => { if (renaming) renameInput.current?.select(); }, [renaming?.id]); // eslint-disable-line react-hooks/exhaustive-deps
  const [ui] = useUiSettings();
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [menu, setMenu] = useState<Menu | null>(null);
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(null);

  const run = async (f: () => Promise<unknown>) => {
    setError(null);
    try {
      await f();
      onChanged();
    } catch (e) {
      setError(errorText(t, asCmdError(e)));
    }
  };

  const toggle = (id: string) =>
    setCollapsed((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });

  const openMenu = (e: MouseEvent, node: ProfileNode | null) => {
    e.preventDefault();
    e.stopPropagation();
    setMenu({ x: e.clientX, y: e.clientY, node });
  };

  const drop = (e: DragEvent, parent: string | null) => {
    e.preventDefault();
    e.stopPropagation();
    setDropTarget(null);
    const id = e.dataTransfer.getData("text/termx-node");
    if (id && id !== parent) void run(() => profileMove(id, parent, null));
  };

  const remove = (node: ProfileNode) => { setDeleting(node); setDeleteAck(false); };
  const confirmDelete = async () => {
    const node = deleting;
    if (!node) return;
    const ids = node.kind === "folder" ? sessionsUnder(nodes, node.id).map((x) => x.id) : [node.id];
    setDeleting(null);
    await run(() => profileDelete(node.id));
    onDeleted?.(ids);
  };

  const rename = (node: ProfileNode) => setRenaming({ id: node.id, value: node.name });
  const commitRename = async () => {
    if (!renaming) return;
    const node = nodes.find((n) => n.id === renaming.id);
    const name = renaming.value.trim();
    if (!name) return; // un nombre vacío no se acepta: se queda editando
    setRenaming(null);
    if (node && name !== node.name) await run(() => profileUpdate(node.id, name, node.settings, node.notes));
  };

  // Búsqueda: por nombre, IP o fabricante; se ven las carpetas que llevan a cada resultado.
  const q = query.trim().toLowerCase();
  const matches = useMemo(() => {
    if (!q) return null;
    const keep = new Set<string>();
    const byId = new Map(nodes.map((n) => [n.id, n]));
    for (const n of nodes) {
      if (n.kind !== "session") continue;
      const v = vendors[n.id] ?? n.settings.device?.vendor ?? "";
      if (`${n.name} ${hostOf(n)} ${v} ${VENDOR_BADGES[v]?.short ?? ""}`.toLowerCase().includes(q)) {
        let cur: ProfileNode | undefined = n;
        while (cur && !keep.has(cur.id)) { keep.add(cur.id); cur = cur.parent ? byId.get(cur.parent) : undefined; }
      }
    }
    return keep;
  }, [q, nodes, vendors]);

  const render = (parent: string | null, depth: number): ReactNode[] =>
    childrenOf(nodes, parent).filter((n) => !matches || matches.has(n.id)).map((n) => {
      const isFolder = n.kind === "folder";
      const open = matches !== null || !collapsed.has(n.id);
      const under = isFolder ? sessionsUnder(nodes, n.id) : [];
      const live = under.filter((s) => status[s.id] === "up").length;
      const vendor = vendors[n.id] ?? n.settings.device?.vendor;
      const badge = vendor ? VENDOR_BADGES[vendor] : undefined;
      const st = status[n.id];
      return (
        <li key={n.id} role="none">
          <div
            role="treeitem" aria-expanded={isFolder ? open : undefined} aria-selected={selected === n.id}
            data-node={n.id} data-kind={n.kind}
            draggable={renaming?.id !== n.id}
            onDragStart={(e) => e.dataTransfer.setData("text/termx-node", n.id)}
            onDragOver={(e) => { if (isFolder) { e.preventDefault(); setDropTarget(n.id); } }}
            onDragLeave={() => setDropTarget((d) => (d === n.id ? null : d))}
            onDrop={(e) => isFolder && drop(e, n.id)}
            onClick={() => { setSelected(n.id); if (isFolder) toggle(n.id); }}
            onDoubleClick={() => !isFolder && onConnect(n.id)}
            onKeyDown={(e) => { if (renaming?.id === n.id) return; if (e.key === "Enter" && !isFolder) onConnect(n.id); if (e.key === "F2") rename(n); if (e.key === "Delete") remove(n); if (e.key === "F4") onEdit({ mode: "edit", node: n }); }}
            onContextMenu={(e) => openMenu(e, n)}
            tabIndex={0}
            title={isFolder ? t("tree.folderTip") : t("tree.sessionTip", { host: hostOf(n) || t("tree.inheritedHost") })}
            className={`group flex cursor-default select-none items-center gap-2 rounded-md px-1.5 text-[13px] outline-none transition-colors focus-visible:ring-1 focus-visible:ring-brand-500/60 ${ui.showHost && !isFolder ? "py-1" : "py-[5px]"} ${selected === n.id ? "bg-ink-800 text-ink-50" : "text-ink-200 hover:bg-ink-800/70 hover:text-ink-50"} ${dropTarget === n.id ? "bg-brand-900/50 ring-1 ring-inset ring-brand-500/40" : ""}`}
            style={{ paddingLeft: 6 + depth * 14 }}
          >
            <span className="grid w-3 shrink-0 place-items-center text-ink-500">
              {isFolder && <ChevronRight size={12} aria-hidden className={`transition-transform ${open ? "rotate-90" : ""}`} />}
            </span>
            {isFolder ? (
              open ? <FolderOpen size={15} aria-hidden className="shrink-0 text-amber-300/80" />
                : <Folder size={15} aria-hidden className="shrink-0 text-amber-300/80" />
            ) : (
              <span className="grid h-[15px] w-[15px] shrink-0 place-items-center">
                <StatusDot status={st} title={t(st === "up" ? "tree.status.up" : st === "down" ? "tree.status.down" : "tree.status.off")} />
              </span>
            )}
            <span className="min-w-0 flex-1">
              {renaming?.id === n.id ? (
                <input ref={renameInput} value={renaming.value} autoFocus data-testid="tree-rename"
                  aria-label={t("tree.newName")}
                  onChange={(e) => setRenaming({ id: n.id, value: e.target.value })}
                  onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}
                  onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === "Enter") void commitRename();
                    if (e.key === "Escape") setRenaming(null);
                  }}
                  onBlur={() => { if (renaming.value.trim()) void commitRename(); else setRenaming(null); }}
                  className={`w-full rounded border bg-ink-950 px-1 text-[13px] text-ink-50 outline-none ${renaming.value.trim() ? "border-brand-500" : "border-red-500"}`} />
              ) : (
                <span className="block truncate">{n.name}</span>
              )}
              {ui.showHost && !isFolder && hostOf(n) && (
                <span className="block truncate font-mono text-[11px] text-ink-500">{hostOf(n)}</span>
              )}
            </span>
            {isFolder && under.length > 0 && (
              <span className="shrink-0 text-[11px] tabular-nums text-ink-500" title={t("tree.liveOfTotal", { live, n: under.length })}>
                {live > 0 && <span className="text-emerald-400">{live}</span>}{live > 0 && " / "}{under.length}
              </span>
            )}
            {badge && (
              <span className="shrink-0 rounded px-1 py-px text-[9.5px] font-semibold tracking-wide group-hover:hidden"
                style={{ color: badge.color, background: `${badge.color}1f` }}>{badge.short}</span>
            )}
            <button className="hidden shrink-0 rounded-md p-0.5 text-ink-500 hover:bg-ink-700 hover:text-ink-100 group-hover:block"
              aria-label={t("tree.actionsOf", { name: n.name })} title={t("tree.moreActions")}
              onClick={(e) => openMenu(e, n)}><MoreHorizontal size={14} aria-hidden /></button>
          </div>
          {isFolder && open && <ul role="group">{render(n.id, depth + 1)}</ul>}
        </li>
      );
    });

  // Menú de escritorio clásico: filas de 24 px, la acción por defecto en negrita, atajo en gris
  // a la derecha y la fila entera del color de marca al pasar el ratón.
  const item = (label: string, action: () => void, opts: { keys?: string; bold?: boolean } = {}) => (
    <button role="menuitem" className={`group flex h-6 w-full items-center justify-between gap-8 pl-6 pr-3 text-left text-[13px] text-ink-100 hover:bg-brand-600 hover:text-white focus:bg-brand-600 focus:text-white focus:outline-none ${opts.bold ? "font-semibold" : ""}`}
      onClick={() => { setMenu(null); action(); }}>
      <span>{label}</span>
      {opts.keys && <kbd className="font-sans text-[11px] font-normal text-ink-500 group-hover:text-white/80 group-focus:text-white/80">{opts.keys}</kbd>}
    </button>
  );
  const sep = <div className="my-1 h-px bg-ink-700" role="separator" />;

  const menuBody = (node: ProfileNode | null) => {
    if (node === null) {
      return (<>
        {item(t("tree.newSessionHere"), () => onEdit({ mode: "new", kind: "session", parent: null }), { bold: true })}
        {item(t("tree.newFolderHere"), () => onEdit({ mode: "new", kind: "folder", parent: null }))}
        {onImport && item(t("import.button"), () => onImport(null))}
      </>);
    }
    if (node.kind === "folder") {
      const ids = sessionsUnder(nodes, node.id).map((s) => s.id);
      return (<>
        {item(t("tree.newSessionHere"), () => onEdit({ mode: "new", kind: "session", parent: node.id }), { bold: true })}
        {item(t("tree.newSubfolder"), () => onEdit({ mode: "new", kind: "folder", parent: node.id }))}
        {onImport && item(t("import.here"), () => onImport(node))}
        {ids.length > 0 && sep}
        {ids.length > 0 && item(t("tree.connectAll"), () => onConnectAll(ids, false))}
        {ids.length > 0 && item(t("tree.connectAllMulti"), () => onConnectAll(ids, true))}
        {sep}
        {item(t("tree.folderProps"), () => onEdit({ mode: "edit", node }), { keys: "F4" })}
        {item(t("tree.rename"), () => rename(node), { keys: "F2" })}
        {node.parent && item(t("tree.moveRoot"), () => run(() => profileMove(node.id, null, null)))}
        {sep}
        {item(t("tree.deleteFolder_"), () => remove(node), { keys: "Supr" })}
      </>);
    }
    return (<>
      {item(t("tree.connect"), () => onConnect(node.id), { keys: "Enter", bold: true })}
      {onOpenSplit && item(t("tree.openSplit"), () => onOpenSplit(node.id))}
      {onOpenSftp && (node.settings.protocol ?? "ssh") === "ssh" && !node.settings.serial && item(t("tree.openSftp"), () => onOpenSftp(node.id), { keys: shortcutHint("sftp") })}
      {sep}
      {item(t("tree.edit"), () => onEdit({ mode: "edit", node }), { keys: "F4" })}
      {item(t("tree.duplicate"), () => run(() => profileDuplicate(node.id)))}
      {hostOf(node) && item(t("tree.copyAddress"), () => {
        void navigator.clipboard?.writeText(hostOf(node)).then(() => onNotice(t("tree.copied", { text: hostOf(node) }))).catch(() => {});
      })}
      {item(t("tree.rename"), () => rename(node), { keys: "F2" })}
      {node.parent && item(t("tree.moveRoot"), () => run(() => profileMove(node.id, null, null)))}
      {sep}
      {item(t("common.delete"), () => remove(node), { keys: "Supr" })}
    </>);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col"
      onContextMenu={(e) => openMenu(e, null)}
      onDragOver={(e) => { e.preventDefault(); setDropTarget("__root"); }}
      onDragLeave={() => setDropTarget(null)}
      onDrop={(e) => drop(e, null)}>
      <div className="flex h-10 shrink-0 items-center justify-between pl-4 pr-2 text-[11px] font-semibold uppercase tracking-wider text-ink-500">
        <span>{t("tree.title")}</span>
        <span className="flex gap-0.5">
          {onImport && (
            <button className="grid h-7 w-7 place-items-center rounded-md transition-colors hover:bg-ink-800 hover:text-ink-200" title={t("import.button")}
              aria-label={t("import.button")} data-testid="tree-import" onClick={() => onImport(null)}><FileSpreadsheet size={15} aria-hidden /></button>
          )}
          <button className="grid h-7 w-7 place-items-center rounded-md transition-colors hover:bg-ink-800 hover:text-ink-200" title={t("tree.newFolderTip")}
            aria-label={t("tree.newFolderTip")} onClick={() => onEdit({ mode: "new", kind: "folder", parent: null })}><FolderPlus size={15} aria-hidden /></button>
          <button className="grid h-7 w-7 place-items-center rounded-md transition-colors hover:bg-ink-800 hover:text-ink-200" title={t("tree.newSessionTip")}
            aria-label={t("tree.newSessionTip")} data-testid="tree-new-session"
            onClick={() => onEdit({ mode: "new", kind: "session", parent: null })}><Plus size={16} aria-hidden /></button>
        </span>
      </div>
      <div className="px-3 pb-2">
        <label className="flex items-center gap-2 rounded-md border border-ink-700/70 bg-ink-950/50 px-2.5 py-1.5 text-xs text-ink-500 focus-within:border-brand-500">
          <Search size={13} aria-hidden />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("tree.searchPh")} aria-label={t("tree.search")}
            data-testid="tree-search" className="min-w-0 flex-1 bg-transparent text-ink-100 outline-none placeholder:text-ink-500"
            onKeyDown={(e) => { if (e.key === "Escape") setQuery(""); }} />
          {query && <button onClick={() => setQuery("")} aria-label={t("common.close")} className="text-ink-500 hover:text-ink-200"><X size={12} aria-hidden /></button>}
        </label>
      </div>
      {error && <p className="px-3 pb-1 text-xs text-red-400">{error}</p>}
      <ul role="tree" aria-label={t("tree.title")} className={`min-h-0 flex-1 overflow-auto px-2 pb-3 ${dropTarget === "__root" ? "bg-brand-950/30" : ""}`}>
        {nodes.length === 0 && (
          <li className="mx-1 mt-2 rounded-lg border border-dashed border-ink-700/80 px-3 py-4 text-xs leading-relaxed text-ink-500">
            {t("tree.empty")}
          </li>
        )}
        {render(null, 0)}
        {matches && matches.size === 0 && <li className="px-3 py-3 text-xs text-ink-500">{t("tree.noMatch", { q: query })}</li>}
      </ul>
      {ui.showLegend && nodes.length > 0 && (
        <div className="flex shrink-0 items-center gap-3 border-t border-ink-800/80 px-4 py-2 text-[11px] text-ink-500" data-testid="tree-legend">
          <span className="flex items-center gap-1.5"><StatusDot status="up" />{t("tree.status.up")}</span>
          <span className="flex items-center gap-1.5"><StatusDot status="down" />{t("tree.status.down")}</span>
          <span className="flex items-center gap-1.5"><StatusDot />{t("tree.status.off")}</span>
        </div>
      )}
      {deleting && (() => {
        const n = deleting.kind === "folder" ? sessionsUnder(nodes, deleting.id).length : 0;
        const needsAck = deleting.kind === "folder" && n > 0;
        return (
          <Modal title={deleting.kind === "folder" ? t("tree.deleteFolderTitle", { name: deleting.name }) : t("tree.deleteSessionTitle", { name: deleting.name })}
            onClose={() => setDeleting(null)}>
            <div className="space-y-3 text-[13px]" data-testid="delete-dialog">
              <ul className="list-disc space-y-1 pl-5 text-ink-300">
                {needsAck && <li>{t("tree.deleteAlsoSessions", { n })}</li>}
                <li>{t("tree.deleteKeepsVault")}</li>
                <li>{t("tree.deleteClosesTabs")}</li>
                <li>{t("tree.deleteNoUndo")}</li>
              </ul>
              {needsAck && (
                <label className="flex items-center gap-2 text-ink-200">
                  <input type="checkbox" checked={deleteAck} onChange={(e) => setDeleteAck(e.target.checked)} data-testid="delete-ack" />
                  {t("tree.deleteAck", { n })}
                </label>
              )}
              <div className="flex justify-end gap-2">
                <button className={btn} onClick={() => setDeleting(null)} autoFocus>{t("common.cancel")}</button>
                <button className={btnDanger} disabled={needsAck && !deleteAck} onClick={() => void confirmDelete()} data-testid="delete-ok">
                  {t("common.delete")}
                </button>
              </div>
            </div>
          </Modal>
        );
      })()}
      {menu && (
        <div className="fixed inset-0 z-50" onMouseDown={() => setMenu(null)} onContextMenu={(e) => { e.preventDefault(); setMenu(null); }}>
          <div role="menu" className="absolute min-w-[220px] overflow-hidden rounded-md border border-ink-700 bg-ink-800 py-1 shadow-xl shadow-black/50"
            style={{ left: Math.min(menu.x, window.innerWidth - 250), top: Math.min(menu.y, window.innerHeight - 340) }}
            onMouseDown={(e) => e.stopPropagation()}>
            {menuBody(menu.node)}
          </div>
        </div>
      )}
    </div>
  );
}
