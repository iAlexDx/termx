// Intérprete de la línea de comando de la pestaña nueva: `ssh user@host -p 2222`,
// `telnet 10.0.0.1 2323`, `serial COM3 9600 8N1`, `ssh://user@host:port`, `open sesión`…
// Devuelve lo que entendió (para mostrarlo antes de conectar) o por qué no lo entiende.
// Sin dependencias de React ni de Tauri: lo prueban las pruebas de `commandLine.test.ts`
// y lo usan el formulario, la barra de comando y la terminal local.
import type { Protocol, SerialSettings } from "../../ipc/profiles";

/** Sesión guardada que la línea de comando puede nombrar. */
export interface SavedRef {
  id: string;
  name: string;
  host?: string;
  protocol?: Protocol;
}

export interface QuickCommand {
  kind: "quick";
  protocol: Protocol;
  host: string;
  port: number;
  user: string;
  /** `-i`: llave privada. Sin ella, la contraseña se pregunta al conectar. */
  keyPath?: string;
  /** `-J`: bastión guardado. */
  jumpId?: string;
  jumpName?: string;
  legacy: boolean;
  log: boolean;
  serial?: SerialSettings;
}

export interface ProfileCommand {
  kind: "profile";
  id: string;
  name: string;
}

export type ParsedCommand = QuickCommand | ProfileCommand;

/** Clave de i18n (bajo `cmdline.`) con sus variables. */
export interface Message {
  key: string;
  vars?: Record<string, string | number>;
}

export interface Note extends Message {
  level: "info" | "warn";
}

export type ParseResult =
  | { ok: true; command: ParsedCommand; notes: Note[] }
  | { ok: false; error: Message };

export const BAUD_RATES = [300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400];
export const DEFAULT_PORT: Record<Protocol, number> = { ssh: 22, telnet: 23, serial: 0 };
/** Palabras con las que la terminal local deja el comando en manos de TermX. */
export const INTERCEPTED = ["ssh", "telnet", "serial", "open"];

const isIpv4 = (s: string) => /^\d{1,3}(\.\d{1,3}){3}$/.test(s);
const badIpv4 = (s: string) => isIpv4(s) && s.split(".").some((o) => Number(o) > 255);
const isHostname = (s: string) => /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)*$/i.test(s);
const looksLikeHost = (s: string, saved: SavedRef[]) =>
  isIpv4(s) || /^\[?[0-9a-f]*:[0-9a-f:]+\]?$/i.test(s) || (s.includes(".") && isHostname(s)) || !!findSaved(s, saved);
const isSerialPort = (s: string) => /^(com\d+|\/dev\/\S+)$/i.test(s);

export function findSaved(name: string, saved: SavedRef[]): SavedRef | undefined {
  const n = name.trim().toLowerCase();
  return n ? saved.find((s) => s.name.toLowerCase() === n) : undefined;
}

/** Separa en palabras respetando comillas: `-i "C:\\mis llaves\\id"`. */
export function tokenize(src: string): string[] {
  return (src.match(/"[^"]*"|'[^']*'|\S+/g) ?? []).map((t) => t.replace(/^(["'])(.*)\1$/, "$2"));
}

interface Target { user: string; host: string; port?: number }

/** `user@host:port`, `[v6]:port`, `host`. Corrige `host@user` (usuario y host al revés). */
function splitTarget(tok: string, saved: SavedRef[], notes: Note[]): Target {
  let user = "";
  let host = tok;
  const at = tok.lastIndexOf("@");
  if (at >= 0) {
    let a = tok.slice(0, at);
    let b = tok.slice(at + 1);
    if (looksLikeHost(a, saved) && !looksLikeHost(b, saved) && !/:\d+$/.test(b)) {
      notes.push({ level: "warn", key: "swapped", vars: { fixed: `${b}@${a}` } });
      [a, b] = [b, a];
    }
    user = a;
    host = b;
  }
  const v6 = /^\[([^\]]+)\](?::(\d+))?$/.exec(host);
  if (v6) return { user, host: v6[1], port: v6[2] ? Number(v6[2]) : undefined };
  const hp = /^([^:]+):(\d+)$/.exec(host);
  if (hp) return { user, host: hp[1], port: Number(hp[2]) };
  return { user, host };
}

function parseFrame(s: string): Pick<SerialSettings, "dataBits" | "parity" | "stopBits"> | null {
  const m = /^([5-8])([neo])([12])$/i.exec(s);
  if (!m) return null;
  const parity = ({ n: "none", e: "even", o: "odd" } as const)[m[2].toLowerCase() as "n" | "e" | "o"];
  return { dataBits: Number(m[1]), parity, stopBits: Number(m[3]) };
}

/**
 * Interpreta una línea. `null` si está vacía. `caps` dice qué protocolos permite la
 * edición (Lite puede dejar fuera Telnet o serie).
 */
export function parseCommand(
  src: string,
  saved: SavedRef[],
  caps: { telnet: boolean; serial: boolean } = { telnet: true, serial: true },
): ParseResult | null {
  const line = src.trim();
  if (!line) return null;
  const notes: Note[] = [];
  let toks = tokenize(line);
  const url = /^(ssh|telnet):\/\/(?:([^@/]+)@)?(\[[^\]]+\]|[^:/]+)(?::(\d+))?\/?$/i.exec(line);
  if (url) toks = [url[1].toLowerCase(), `${url[2] ? `${url[2]}@` : ""}${url[3]}${url[4] ? `:${url[4]}` : ""}`];

  const first = toks[0];
  let cmd = first.toLowerCase();
  let args = toks.slice(1);

  // Sesión guardada: `open nombre`, `/S nombre` (SecureCRT) o el nombre a secas.
  if (cmd === "open" || first === "/S" || first === "/s") {
    const name = args.join(" ");
    if (!name) return { ok: false, error: { key: "missingSession" } };
    const s = findSaved(name, saved);
    if (!s) return { ok: false, error: { key: "unknownSession", vars: { name } } };
    return { ok: true, command: { kind: "profile", id: s.id, name: s.name }, notes };
  }
  const whole = findSaved(line, saved);
  if (whole && !["ssh", "telnet", "serial"].includes(cmd)) {
    notes.push({ level: "info", key: "savedSession" });
    return { ok: true, command: { kind: "profile", id: whole.id, name: whole.name }, notes };
  }

  if (isSerialPort(first)) {
    cmd = "serial";
    args = toks;
  } else if (!["ssh", "telnet", "serial"].includes(cmd)) {
    if (first.includes("@") || looksLikeHost(first, saved)) {
      cmd = "ssh";
      args = toks;
      notes.push({ level: "info", key: "assumedSsh" });
    } else {
      return { ok: false, error: { key: "unknownCommand", vars: { word: first } } };
    }
  }
  const protocol = cmd as Protocol;
  if (protocol !== "ssh" && !caps[protocol]) {
    return { ok: false, error: { key: "notInEdition", vars: { protocol } } };
  }

  if (protocol === "serial") {
    const serial: SerialSettings = { port: "", baudRate: 9600, dataBits: 8, parity: "none", stopBits: 1, flowControl: "none" };
    let log = false;
    let baudGiven = false;
    for (let i = 0; i < args.length; i++) {
      const a = args[i];
      if (a === "-b" || a === "--baud") {
        const v = args[++i];
        if (!v || !/^\d+$/.test(v)) return { ok: false, error: { key: "missingValue", vars: { option: a } } };
        serial.baudRate = Number(v);
        baudGiven = true;
      } else if (a === "--log") log = true;
      else if (a === "--xonxoff") serial.flowControl = "software";
      else if (a === "--rtscts") serial.flowControl = "hardware";
      else if (isSerialPort(a)) serial.port = /^com/i.test(a) ? a.toUpperCase() : a;
      else if (/^\d+$/.test(a)) { serial.baudRate = Number(a); baudGiven = true; }
      else if (parseFrame(a)) Object.assign(serial, parseFrame(a));
      else notes.push({ level: "warn", key: "ignored", vars: { word: a } });
    }
    if (!serial.port) return { ok: false, error: { key: "missingSerialPort" } };
    if (!baudGiven) notes.push({ level: "info", key: "defaultBaud" });
    else if (!BAUD_RATES.includes(serial.baudRate)) notes.push({ level: "warn", key: "oddBaud", vars: { baud: serial.baudRate } });
    return { ok: true, command: { kind: "quick", protocol, host: "", port: 0, user: "", legacy: false, log, serial }, notes };
  }

  let port: number | undefined;
  let user = "";
  let keyPath: string | undefined;
  let jump: string | undefined;
  let legacy = false;
  let log = false;
  const positional: string[] = [];
  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    const value = () => args[++i];
    if (a === "-p" || a === "--port" || (protocol === "ssh" && /^-p\d+$/.test(a))) {
      const v = a.length > 2 && a.startsWith("-p") && a !== "--port" ? a.slice(2) : value();
      if (!v || !/^\d+$/.test(v)) return { ok: false, error: { key: "missingValue", vars: { option: "-p" } } };
      port = Number(v);
    } else if (a === "-l") {
      const v = value();
      if (!v) return { ok: false, error: { key: "missingValue", vars: { option: a } } };
      user = v;
    } else if (a === "-i" && protocol === "ssh") {
      const v = value();
      if (!v) return { ok: false, error: { key: "missingValue", vars: { option: a } } };
      keyPath = v;
    } else if (a === "-J" && protocol === "ssh") {
      const v = value();
      if (!v) return { ok: false, error: { key: "missingValue", vars: { option: a } } };
      jump = v;
    } else if (a === "-o" && protocol === "ssh") {
      const v = value() ?? "";
      // Los algoritmos viejos que se piden con -o equivalen al modo legacy de TermX.
      if (/kex|cipher|hostkey|pubkeyaccepted/i.test(v) && /sha1|cbc|group1|group14|dss|ssh-rsa/i.test(v)) legacy = true;
      else notes.push({ level: "warn", key: "ignoredOption", vars: { option: `-o ${v}` } });
    } else if (a === "--legacy") legacy = true;
    else if (a === "--log") log = true;
    else if (a.startsWith("-") && a.length > 1) notes.push({ level: "warn", key: "ignoredOption", vars: { option: a } });
    else positional.push(a);
  }
  if (!positional.length) return { ok: false, error: { key: "missingHost", vars: { protocol } } };
  const t = splitTarget(positional[0], saved, notes);
  if (t.user && !user) user = t.user;
  if (t.port !== undefined && port === undefined) port = t.port;
  let rest = positional.slice(1);
  if (protocol === "telnet" && rest[0] && /^\d+$/.test(rest[0]) && port === undefined) {
    port = Number(rest[0]);
    rest = rest.slice(1);
  }
  if (rest.length) notes.push({ level: "info", key: "remoteCommand", vars: { cmd: rest.join(" ") } });

  let host = t.host;
  if (!host) return { ok: false, error: { key: "missingHost", vars: { protocol } } };
  if (badIpv4(host)) return { ok: false, error: { key: "badIp", vars: { host } } };
  if (!isIpv4(host) && !host.includes(":") && !isHostname(host)) return { ok: false, error: { key: "badHost", vars: { host } } };
  if (port !== undefined && !(port >= 1 && port <= 65535)) return { ok: false, error: { key: "badPort" } };

  // `ssh core-sw1` a secas abre la sesión guardada con todo lo que hereda.
  const named = findSaved(host, saved);
  if (named && !user && port === undefined && !keyPath && !jump && !legacy && !log && (named.protocol ?? "ssh") === protocol) {
    notes.push({ level: "info", key: "savedSession" });
    return { ok: true, command: { kind: "profile", id: named.id, name: named.name }, notes };
  }
  if (named?.host) {
    notes.push({ level: "info", key: "savedHost", vars: { name: named.name, host: named.host } });
    host = named.host;
  }

  let jumpId: string | undefined;
  let jumpName: string | undefined;
  if (jump) {
    const j = findSaved(jump, saved);
    if (!j || (j.protocol ?? "ssh") !== "ssh") return { ok: false, error: { key: "jumpNotSaved", vars: { name: jump } } };
    jumpId = j.id;
    jumpName = j.name;
  }
  if (protocol === "ssh" && !user) notes.push({ level: "warn", key: "noUser" });
  return {
    ok: true,
    command: { kind: "quick", protocol, host, port: port ?? DEFAULT_PORT[protocol], user, keyPath, jumpId, jumpName, legacy, log },
    notes,
  };
}

const quote = (s: string) => (/\s/.test(s) ? `"${s}"` : s);

/** El comando equivalente a una conexión rápida (para enseñar la sintaxis desde el formulario). */
export function toCommand(c: QuickCommand): string {
  if (c.protocol === "serial") {
    const s = c.serial;
    if (!s?.port) return "";
    const frame = `${s.dataBits}${s.parity[0].toUpperCase()}${s.stopBits}`;
    const flow = s.flowControl === "software" ? " --xonxoff" : s.flowControl === "hardware" ? " --rtscts" : "";
    return `serial ${quote(s.port)} ${s.baudRate}${frame !== "8N1" ? ` ${frame}` : ""}${flow}${c.log ? " --log" : ""}`;
  }
  if (!c.host.trim()) return "";
  const host = c.host.includes(":") ? `[${c.host}]` : c.host;
  const def = c.port === DEFAULT_PORT[c.protocol] || !c.port;
  if (c.protocol === "telnet") {
    return `telnet ${c.user ? `-l ${quote(c.user)} ` : ""}${host}${def ? "" : ` ${c.port}`}${c.log ? " --log" : ""}`;
  }
  return [
    `ssh ${c.user ? `${c.user}@` : ""}${host}`,
    def ? "" : ` -p ${c.port}`,
    c.keyPath ? ` -i ${quote(c.keyPath)}` : "",
    c.jumpName ? ` -J ${quote(c.jumpName)}` : "",
    c.legacy ? " --legacy" : "",
    c.log ? " --log" : "",
  ].join("");
}

/** Título de la pestaña: `user@host:2222`, `COM3 · 9600`, nombre de la sesión. */
export function commandTitle(c: ParsedCommand): string {
  if (c.kind === "profile") return c.name;
  if (c.protocol === "serial") return c.serial?.port ?? "";
  return `${c.user ? `${c.user}@` : ""}${c.host}${c.port !== DEFAULT_PORT[c.protocol] ? `:${c.port}` : ""}`;
}

/**
 * Sigue lo que se escribe en la terminal local para saber qué línea hay al pulsar Enter.
 * Solo es fiable con texto tecleado: flechas, Tab (autocompletar) o pegar con saltos
 * dejan la línea "desconocida" hasta el próximo Enter y entonces no se intercepta nada.
 */
export class LineTracker {
  private buf = "";
  private known = true;

  /** Devuelve la línea completa si `data` la termina con Enter; `undefined` si no. */
  feed(data: string): { line: string | null } | undefined {
    if (data === "\r") {
      const line = this.known ? this.buf : null;
      this.reset();
      return { line };
    }
    if (data === "\x7f" || data === "\b") { this.buf = this.buf.slice(0, -1); return; }
    if (data === "\x03" || data === "\x15") { this.reset(); return; } // Ctrl+C, Ctrl+U
    if (data.includes("\r") || data.includes("\n") || data.includes("\t") || data.includes("\x1b") || /[\x00-\x1f]/.test(data)) {
      this.known = false;
      if (data.endsWith("\r")) { this.reset(); return { line: null }; }
      return;
    }
    this.buf += data;
    return;
  }

  /** Lo que lleva escrito, o `null` si se perdió la pista. */
  current(): string | null {
    return this.known ? this.buf : null;
  }

  reset() {
    this.buf = "";
    this.known = true;
  }
}
