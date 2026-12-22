// Sesiones de otros clientes → filas de la vista previa, y filas → lote para `profiles_import`.
// Sin dependencias de React ni de Tauri, para probarlo con `node --test`.
import type { ClientSession, ImportItem } from "../../ipc/importSessions";
import type { Protocol, ProfileNode, Settings } from "../../ipc/profiles";
import { folderPath, rowNotes, rowSettings, type BatchRow } from "./batch.ts";

const DEFAULT_PORT: Record<Protocol, number> = { ssh: 22, telnet: 23, serial: 0 };

/** ¿`b` abre el mismo equipo que `a`? Un usuario sin definir (heredado) no los distingue. */
function sameTarget(a: Settings, b: Settings): boolean {
  const pa = a.protocol ?? "ssh", pb = b.protocol ?? "ssh";
  if (pa !== pb) return false;
  const eq = (x?: string, y?: string) => !!x && !!y && x.toLowerCase() === y.toLowerCase();
  if (pa === "serial") return eq(a.serial?.port, b.serial?.port);
  return eq(a.host, b.host) && (a.port ?? DEFAULT_PORT[pa]) === (b.port ?? DEFAULT_PORT[pb])
    && (!a.username || !b.username || a.username === b.username);
}

export function clientRows(sessions: ClientSession[], existing: ProfileNode[]): BatchRow[] {
  const saved = existing.filter((n) => n.kind === "session");
  return sessions.map((s, i) => {
    const protocol = s.settings.protocol ?? "ssh";
    const host = (protocol === "serial" ? s.settings.serial?.port : s.settings.host) ?? "";
    const old = host ? saved.find((n) => sameTarget(n.settings, s.settings)) : undefined;
    return {
      line: i + 1, name: s.name, host, protocol,
      port: protocol === "serial" ? s.settings.serial?.baudRate : s.settings.port,
      user: s.settings.username, folder: s.folder, tags: "", notes: s.notes,
      status: !host ? "error" : old ? "exists" : "ready",
      error: host ? undefined : "import.err.noHost",
      existingId: old?.id, settings: s.settings, jump: s.jump ?? undefined,
      warnings: s.warnings, gateway: s.gateway,
    };
  });
}

export type DupMode = "skip" | "duplicate" | "update";

export interface PlanOptions {
  dup: DupMode;
  /** Filas que el usuario desmarcó. */
  off: ReadonlySet<number>;
  nodes: ProfileNode[];
  defFolder: string;
  gatewaysFolder: string;
  tagsLabel: string;
  /** Texto de los avisos de una fila para dejarlos en las notas. */
  warningsNote: (row: BatchRow) => string;
}

export interface Plan {
  items: ImportItem[];
  /** Filas que se importan. */
  included: Set<number>;
  /** Bastiones que se importan aunque se desmarquen, porque otra fila los usa. */
  required: Set<number>;
}

/** Qué se crea o actualiza, con los bastiones que hagan falta aunque estén desmarcados. */
export function planImport(rows: BatchRow[], o: PlanOptions): Plan {
  const possible = (i: number) => rows[i].status === "ready" || (rows[i].status === "exists" && o.dup !== "skip");
  const included = new Set<number>(), required = new Set<number>();
  const visit = (i: number) => {
    included.add(i);
    const j = rows[i].jump;
    if (j === undefined || !possible(j)) return;
    required.add(j);
    if (!included.has(j)) visit(j);
  };
  rows.forEach((_, i) => { if (possible(i) && !o.off.has(i) && !included.has(i)) visit(i); });

  const order = [...included].sort((a, b) => a - b);
  const position = new Map(order.map((row, at) => [row, at]));
  const items = order.map((i): ImportItem => {
    const row = rows[i];
    let settings = rowSettings(row);
    const notes = [rowNotes(row, o.tagsLabel), row.warnings?.length ? o.warningsNote(row) : ""].filter(Boolean).join("\n");
    // El bastión va en el lote o ya estaba guardado; con el host vacío no hay a qué saltar.
    let jumpItem: number | undefined;
    if (row.jump !== undefined) {
      jumpItem = position.get(row.jump);
      const saved = rows[row.jump].existingId;
      if (jumpItem === undefined && saved) settings = { ...settings, jump: saved };
    }
    const old = row.status === "exists" && o.dup === "update" ? o.nodes.find((n) => n.id === row.existingId) : undefined;
    if (old) {
      const fresh = Object.fromEntries(Object.entries(settings).filter(([, v]) => v !== undefined));
      return { name: row.name || old.name, folder: [], settings: { ...old.settings, ...fresh }, notes: notes || old.notes, jumpItem, updateId: old.id };
    }
    const folder = row.gateway ? [o.gatewaysFolder] : row.folder.length ? row.folder : folderPath(o.defFolder);
    return { name: row.name || row.host, folder, settings, notes, jumpItem };
  });
  return { items, included, required };
}
