import { useState, type DragEvent, type MouseEvent } from "react";
import { profileDelete, profileDuplicate, profileMove, type ProfileNode } from "../../ipc/profiles";
import { asCmdError } from "../../ipc/error";
import { useDialogs } from "../dialogs/Dialogs";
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
      setError(asCmdError(e).message);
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
    const what = node.kind === "folder" ? `la carpeta «${node.name}» y todo su contenido` : `la sesión «${node.name}»`;
    if (await dialogs.confirm("Borrar", `¿Borrar ${what}?`)) await run(() => profileDelete(node.id));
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
            title={isFolder ? undefined : `${n.settings.host ?? "(host heredado)"} · doble clic para conectar`}
            className={`group flex cursor-default select-none items-center gap-1.5 rounded px-1.5 py-1 text-sm hover:bg-neutral-800 ${dropTarget === n.id ? "bg-sky-900/50" : ""}`}
            style={{ paddingLeft: 6 + depth * 14 }}
          >
            <span className="w-3 text-[10px] text-neutral-500">{isFolder ? (open ? "▾" : "▸") : ""}</span>
            {isFolder ? (
              <span className="text-amber-400/80">▣</span>
            ) : (
              <span className="inline-block h-2 w-2 rounded-full" style={{ background: n.settings.color ?? (inherited(nodes, n.parent, "color")?.value as string | undefined) ?? "#525252" }} />
            )}
            <span className="flex-1 truncate">{n.name}</span>
            <button className="hidden text-xs text-neutral-500 hover:text-neutral-200 group-hover:inline"
              aria-label="Opciones" onClick={(e) => openMenu(e, n)}>⋯</button>
          </div>
          {isFolder && open && <ul>{render(n.id, depth + 1)}</ul>}
        </li>
      );
    });

  const item = (label: string, action: () => void, danger = false) => (
    <button className={`block w-full px-3 py-1.5 text-left text-sm hover:bg-neutral-700 ${danger ? "text-red-400" : ""}`}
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
      <div className="flex items-center justify-between px-2 py-2 text-xs uppercase tracking-wide text-neutral-500">
        <span>Sesiones</span>
        <span className="space-x-2 normal-case">
          <button className="hover:text-neutral-200" title="Nueva carpeta"
            onClick={() => onEdit({ mode: "new", kind: "folder", parent: null })}>+ carpeta</button>
          <button className="hover:text-neutral-200" title="Nueva sesión"
            onClick={() => onEdit({ mode: "new", kind: "session", parent: null })}>+ sesión</button>
        </span>
      </div>
      {error && <p className="px-2 text-xs text-red-400">{error}</p>}
      <ul className={`min-h-0 flex-1 overflow-auto px-1 pb-4 ${dropTarget === "__root" ? "bg-sky-950/30" : ""}`}>
        {nodes.length === 0 && (
          <li className="px-2 py-4 text-xs text-neutral-500">
            Aún no hay sesiones guardadas. Crea carpetas (por cliente, sitio o rol) y fija en ellas
            usuario, credencial o modo legacy: las sesiones de dentro lo heredan.
          </li>
        )}
        {render(null, 0)}
      </ul>
      {menu && (
        <div className="fixed inset-0 z-50" onMouseDown={() => setMenu(null)} onContextMenu={(e) => { e.preventDefault(); setMenu(null); }}>
          <div className="absolute min-w-44 rounded border border-neutral-700 bg-neutral-800 py-1 shadow-xl"
            style={{ left: menu.x, top: menu.y }} onMouseDown={(e) => e.stopPropagation()}>
            {menu.node?.kind === "session" && item("Conectar", () => onConnect(menu.node!.id))}
            {item("Nueva sesión aquí", () => onEdit({ mode: "new", kind: "session", parent: folderFor(menu.node) }))}
            {item("Nueva carpeta aquí", () => onEdit({ mode: "new", kind: "folder", parent: folderFor(menu.node) }))}
            {menu.node && item("Editar…", () => onEdit({ mode: "edit", node: menu.node! }))}
            {menu.node && item("Duplicar", () => run(() => profileDuplicate(menu.node!.id)))}
            {menu.node?.parent && item("Mover a la raíz", () => run(() => profileMove(menu.node!.id, null, null)))}
            {menu.node && item("Borrar", () => remove(menu.node!), true)}
          </div>
        </div>
      )}
    </div>
  );
}
