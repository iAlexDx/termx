import { ChevronRight, Folder, FolderOpen, MoreHorizontal } from "lucide-react";
import { useState, type DragEvent, type MouseEvent } from "react";
import { profileDelete, profileDuplicate, profileMove, type ProfileNode } from "../../ipc/profiles";
import { asCmdError } from "../../ipc/error";
import { useDialogs } from "../dialogs/Dialogs";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { childrenOf, inherited } from "./tree";

export type EditRequest =
  | { mode: "new"; kind: "folder" | "session"; parent: string | null }
  | { mode: "edit"; node: ProfileNode };

interface Props {
  nodes: ProfileNode[];
  onConnect: (id: string) => void;
  onEdit: (req: EditRequest) => void;
  onChanged: () => void;
}

interface Menu {
  x: number;
  y: number;
  node: ProfileNode | null;
}

/** Árbol de sesiones: doble clic conecta, arrastrar mueve, clic derecho abre el menú. */
export function SessionTree({ nodes, onConnect, onEdit, onChanged }: Props) {
  const t = useT();
  const dialogs = useDialogs();
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [menu, setMenu] = useState<Menu | null>(null);
  const [dropTarget, setDropTarget] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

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

  const remove = async (node: ProfileNode) => {
    const msg = node.kind === "folder" ? t("tree.deleteFolder", { name: node.name }) : t("tree.deleteSession", { name: node.name });
    if (await dialogs.confirm(t("tree.deleteTitle"), msg)) await run(() => profileDelete(node.id));
  };

  const render = (parent: string | null, depth: number) =>
    childrenOf(nodes, parent).map((n) => {
      const isFolder = n.kind === "folder";
      const open = !collapsed.has(n.id);
      return (
        <li key={n.id}>
          <div
            draggable
            onDragStart={(e) => e.dataTransfer.setData("text/termx-node", n.id)}
            onDragOver={(e) => { if (isFolder) { e.preventDefault(); setDropTarget(n.id); } }}
            onDragLeave={() => setDropTarget((t) => (t === n.id ? null : t))}
            onDrop={(e) => isFolder && drop(e, n.id)}
            onClick={() => isFolder && toggle(n.id)}
            onDoubleClick={() => !isFolder && onConnect(n.id)}
            onContextMenu={(e) => openMenu(e, n)}
            title={isFolder ? undefined : t("tree.sessionTip", { host: n.settings.host ?? t("tree.inheritedHost") })}
            className={`group flex cursor-default select-none items-center gap-2 rounded-md px-1.5 py-1 text-[13px] text-ink-200 transition-colors hover:bg-ink-800/80 hover:text-ink-50 ${dropTarget === n.id ? "bg-brand-900/50 ring-1 ring-inset ring-brand-500/40" : ""}`}
            style={{ paddingLeft: 6 + depth * 14 }}
          >
            <span className="grid w-3 place-items-center text-ink-500">
              {isFolder && <ChevronRight size={12} aria-hidden className={`transition-transform ${open ? "rotate-90" : ""}`} />}
            </span>
            {isFolder ? (
              open ? <FolderOpen size={15} aria-hidden className="shrink-0 text-amber-300/80" />
                : <Folder size={15} aria-hidden className="shrink-0 text-amber-300/80" />
            ) : (
              <span className="grid h-[15px] w-[15px] shrink-0 place-items-center">
                <span className="h-2 w-2 rounded-full ring-2 ring-ink-900" style={{ background: n.settings.color ?? (inherited(nodes, n.parent, "color")?.value as string | undefined) ?? "#636d81" }} />
              </span>
            )}
            <span className="flex-1 truncate">{n.name}</span>
            <button className="hidden rounded-md p-0.5 text-ink-500 hover:bg-ink-700 hover:text-ink-100 group-hover:block"
              aria-label={t("tree.options")} onClick={(e) => openMenu(e, n)}><MoreHorizontal size={14} aria-hidden /></button>
          </div>
          {isFolder && open && <ul>{render(n.id, depth + 1)}</ul>}
        </li>
      );
    });

  const item = (label: string, action: () => void, danger = false) => (
    <button className={`block w-full rounded-md px-2.5 py-1.5 text-left text-[13px] transition-colors ${danger ? "text-red-400 hover:bg-red-500/10" : "text-ink-200 hover:bg-ink-700/70 hover:text-ink-50"}`}
      onClick={() => { setMenu(null); action(); }}>{label}</button>
  );

  const folderFor = (node: ProfileNode | null) =>
    node === null ? null : node.kind === "folder" ? node.id : node.parent;

  return (
    <div className="flex min-h-0 flex-1 flex-col"
      onContextMenu={(e) => openMenu(e, null)}
      onDragOver={(e) => { e.preventDefault(); setDropTarget("__root"); }}
      onDragLeave={() => setDropTarget(null)}
      onDrop={(e) => drop(e, null)}>
      <div className="flex items-center justify-between px-4 pb-1.5 pt-3 text-[11px] font-semibold uppercase tracking-wider text-ink-500">
        <span>{t("tree.title")}</span>
        <span className="flex gap-1 font-medium normal-case tracking-normal">
          <button className="rounded-md px-1.5 py-0.5 transition-colors hover:bg-ink-800 hover:text-ink-200" title={t("tree.newFolderTip")}
            onClick={() => onEdit({ mode: "new", kind: "folder", parent: null })}>{t("tree.addFolder")}</button>
          <button className="rounded-md px-1.5 py-0.5 transition-colors hover:bg-ink-800 hover:text-ink-200" title={t("tree.newSessionTip")}
            onClick={() => onEdit({ mode: "new", kind: "session", parent: null })}>{t("tree.addSession")}</button>
        </span>
      </div>
      {error && <p className="px-2 text-xs text-red-400">{error}</p>}
      <ul className={`min-h-0 flex-1 overflow-auto px-2 pb-4 ${dropTarget === "__root" ? "bg-brand-950/30" : ""}`}>
        {nodes.length === 0 && (
          <li className="mx-1 mt-2 rounded-lg border border-dashed border-ink-700/80 px-3 py-4 text-xs leading-relaxed text-ink-500">
            {t("tree.empty")}
          </li>
        )}
        {render(null, 0)}
      </ul>
      {menu && (
        <div className="fixed inset-0 z-50" onMouseDown={() => setMenu(null)} onContextMenu={(e) => { e.preventDefault(); setMenu(null); }}>
          <div className="absolute min-w-48 rounded-lg border border-ink-700/80 bg-ink-800/95 p-1 shadow-xl shadow-black/50 backdrop-blur"
            style={{ left: menu.x, top: menu.y }} onMouseDown={(e) => e.stopPropagation()}>
            {menu.node?.kind === "session" && item(t("tree.connect"), () => onConnect(menu.node!.id))}
            {item(t("tree.newSessionHere"), () => onEdit({ mode: "new", kind: "session", parent: folderFor(menu.node) }))}
            {item(t("tree.newFolderHere"), () => onEdit({ mode: "new", kind: "folder", parent: folderFor(menu.node) }))}
            {menu.node && item(t("tree.edit"), () => onEdit({ mode: "edit", node: menu.node! }))}
            {menu.node && item(t("tree.duplicate"), () => run(() => profileDuplicate(menu.node!.id)))}
            {menu.node?.parent && item(t("tree.moveRoot"), () => run(() => profileMove(menu.node!.id, null, null)))}
            {menu.node && item(t("common.delete"), () => remove(menu.node!), true)}
          </div>
        </div>
      )}
    </div>
  );
}
