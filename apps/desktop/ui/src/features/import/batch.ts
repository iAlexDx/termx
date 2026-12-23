// Importar sesiones en lote: de las filas del archivo (plantilla de Excel o CSV) a sesiones
// listas para crear, con su estado para la vista previa. Sin dependencias de React ni de Tauri
// para poder probarlo con `node --test`.
import type { AuthSetting, Protocol, Settings } from "../../ipc/profiles";

export type RowStatus = "ready" | "error" | "exists";

export interface BatchRow {
  /** Fila del archivo (1 = cabecera), para que el usuario la encuentre. */
  line: number;
  name: string;
  host: string;
  protocol: Protocol;
  port?: number;
  user?: string;
  credential?: string;
  credentialId?: string;
  vendor?: { vendor: string; os: string };
  /** Ruta de carpetas (" / " en el archivo); vacía = la carpeta por defecto. */
  folder: string[];
  tags: string;
  notes: string;
  status: RowStatus;
  /** Clave de i18n del problema (`import.err.*`) cuando status = error. */
  error?: string;
  /** Sesión que ya tiene ese equipo (status = exists). */
  existingId?: string;
  /** Sesión de otro cliente: ajustes ya completos (si no, salen de `rowSettings`). */
  settings?: Settings;
  /** Bastión: posición en la lista de filas. */
  jump?: number;
  warnings?: { code: string; detail: string }[];
  /** Bastión que el archivo menciona pero no guarda como sesión. */
  gateway?: boolean;
}

export interface BatchContext {
  existing: { id: string; host?: string; protocol?: Protocol }[];
  /** `null` = bóveda cerrada: no se pueden resolver credenciales por nombre. */
  credentials: { id: string; label: string }[] | null;
  vendors: { vendor: string; os: string }[];
}

const COLUMNS = {
  name: ["nombre", "name"],
  host: ["host o ip", "host", "ip", "host or ip", "direccion", "address"],
  protocol: ["protocolo", "protocol"],
  port: ["puerto", "port"],
  user: ["usuario", "user", "username"],
  auth: ["autenticacion", "authentication", "auth"],
  credential: ["credencial de la boveda", "credencial", "credential", "vault credential"],
  vendor: ["fabricante", "vendor"],
  folder: ["carpeta", "folder"],
  tags: ["etiquetas", "tags"],
  notes: ["notas", "notes"],
} as const;
type Column = keyof typeof COLUMNS;

/** Minúsculas, sin acentos, sin asteriscos ni espacios de más. */
export const norm = (s: string) =>
  s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/\*/g, "").trim().toLowerCase().replace(/\s+/g, " ");

const PROTOCOLS: Record<string, Protocol> = {
  ssh: "ssh", ssh2: "ssh", telnet: "telnet", serie: "serial", serial: "serial", consola: "serial", console: "serial",
};

/** Palabras que identifican a cada fabricante en la columna Fabricante (vacío o "detectar" = automático). */
const VENDOR_WORDS: [string, string][] = [
  ["comware", "hp_comware"], ["h3c", "hp_comware"], ["aruba", "hp_aruba"], ["cisco", "cisco"], ["huawei", "huawei"],
  ["vrp", "huawei"], ["juniper", "juniper"], ["junos", "juniper"], ["nokia", "nokia"], ["sr os", "nokia"],
  ["mikrotik", "mikrotik"], ["routeros", "mikrotik"], ["forti", "fortinet"], ["linux", "linux"],
];

/** Separa "Cliente / Sitio" en ["Cliente", "Sitio"]. */
export const folderPath = (s: string) => s.split("/").map((x) => x.trim()).filter(Boolean);

export function parseBatch(rows: string[][], ctx: BatchContext): { rows: BatchRow[]; error?: string } {
  const head = rows.findIndex((r) => r.some((c) => COLUMNS.host.includes(norm(c) as never)));
  if (head < 0) return { rows: [], error: "import.err.noHeader" };
  const idx: Partial<Record<Column, number>> = {};
  rows[head].forEach((c, i) => {
    const n = norm(c);
    for (const [col, names] of Object.entries(COLUMNS) as [Column, readonly string[]][]) {
      if (idx[col] === undefined && names.includes(n)) idx[col] = i;
    }
  });
  const seen = new Set<string>();
  const out: BatchRow[] = [];
  rows.slice(head + 1).forEach((r, k) => {
    const get = (c: Column) => (idx[c] === undefined ? "" : (r[idx[c]!] ?? "").trim());
    if (!r.some((c) => c.trim())) return;
    const row: BatchRow = {
      line: head + k + 2, name: get("name"), host: get("host"), protocol: "ssh",
      user: get("user") || undefined, credential: get("credential") || undefined,
      folder: folderPath(get("folder")), tags: get("tags"), notes: get("notes"), status: "ready",
    };
    const fail = (e: string) => { if (row.status !== "error") { row.status = "error"; row.error = e; } };
    if (!row.host) fail("import.err.noHost");
    const proto = norm(get("protocol"));
    if (proto) {
      if (PROTOCOLS[proto]) row.protocol = PROTOCOLS[proto];
      else fail("import.err.protocol");
    }
    const port = get("port");
    if (port) {
      const n = Number(port);
      if (!Number.isInteger(n) || n < 1 || n > (row.protocol === "serial" ? 4_000_000 : 65535)) fail("import.err.port");
      else row.port = n;
    }
    const auth = norm(get("auth"));
    const wantsVault = auth.startsWith("boveda") || auth.startsWith("vault") || auth.startsWith("llave") || auth.includes("key")
      || (!auth && !!row.credential);
    if (auth && !wantsVault && !["contrasena", "password", "preguntar", "prompt"].includes(auth)) fail("import.err.auth");
    if (wantsVault && row.protocol !== "serial") {
      if (!row.credential) fail("import.err.noCredential");
      else if (ctx.credentials === null) fail("import.err.vaultLocked");
      else {
        const c = ctx.credentials.find((x) => norm(x.label) === norm(row.credential!));
        if (c) row.credentialId = c.id;
        else fail("import.err.credential");
      }
    }
    const vendor = norm(get("vendor"));
    if (vendor && !vendor.startsWith("detect") && !vendor.startsWith("auto")) {
      const id = VENDOR_WORDS.find(([w]) => vendor.includes(w))?.[1];
      const v = ctx.vendors.find((x) => x.vendor === id);
      if (v) row.vendor = v;
      else fail("import.err.vendor");
    }
    if (row.status === "ready" && row.host) {
      const key = `${row.protocol}|${norm(row.host)}|${row.port ?? ""}`;
      const ex = ctx.existing.find((x) => x.host && norm(x.host) === norm(row.host) && (x.protocol ?? "ssh") === row.protocol);
      if (seen.has(key)) fail("import.err.repeated");
      else if (ex) { row.status = "exists"; row.existingId = ex.id; }
      seen.add(key);
    }
    out.push(row);
  });
  return { rows: out };
}

/** Ajustes de la sesión a crear. Un nombre vacío = el host (TermX lo cambia por el del prompt). */
export function rowSettings(row: BatchRow): Settings {
  if (row.settings) return row.settings;
  const auth: AuthSetting | undefined = row.credentialId ? { kind: "vault", credentialId: row.credentialId } : undefined;
  if (row.protocol === "serial") {
    return {
      protocol: "serial",
      serial: { port: row.host, baudRate: row.port ?? 9600, dataBits: 8, parity: "none", stopBits: 1, flowControl: "none" },
      device: row.vendor ? { ...row.vendor, force: false } : undefined,
    };
  }
  return {
    protocol: row.protocol,
    host: row.host,
    port: row.port,
    username: row.user,
    auth,
    device: row.vendor ? { ...row.vendor, force: false } : undefined,
  };
}

export const rowNotes = (row: BatchRow, tagsLabel: string) =>
  [row.notes, row.tags ? `${tagsLabel}: ${row.tags}` : ""].filter(Boolean).join("\n");
