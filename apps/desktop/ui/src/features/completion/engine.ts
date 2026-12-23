// Lógica del autocompletado, sin terminal ni IPC (probada en ui/test/completion.test.mjs).
//
// Todo parte de lo que se ve en pantalla: qué hay entre el prompt y el cursor. Así funciona
// igual en Linux, Cisco o Huawei, por SSH, Telnet o serie, sin instalar ni ejecutar nada en el
// equipo; y lo que no se ve (una contraseña sin eco) nunca se sugiere ni se guarda.
import type { HistoryEntry, RemoteCommand } from "../../ipc/history";
import type { Entry } from "../../ipc/sftp";

// ---------- Prompt ----------

/** Intérpretes que terminan en `>` o `#` pero no son la CLI del equipo. */
const REPL = /^\s*(mysql|mariadb|sqlite|s?ftp|redis|mongo\w*)(\s.*)?>\s*$|^\s*(>>>|\.\.\.)|^[\w-]+[=\-(*!^]+[#>]\s*$|:\d+(\[\d+\])?>\s*$/i;
const QUESTION = /pass(word|phrase|code)|contrase|confirm|y\/n|yes\/no|\bs\/n\b/i;

/** ¿El texto a la izquierda del cursor es un prompt esperando un comando? */
export function looksLikePrompt(text: string): boolean {
  const s = text.trim();
  if (!s || s === ">" || s.length > 200 || QUESTION.test(s) || REPL.test(text) || /\d%$/.test(s)) return false;
  // Huawei y Comware en system-view: `[HW01]`, `[*HW01-GigabitEthernet0/0/1]`.
  return /[#$%>❯➜»λ]$/.test(s) || /^\[[~*]?[\w.\-/:]+\]$/.test(s);
}

export interface ShellPlace {
  host?: string;
  user?: string;
  /** `~`, `~/x` o absoluta. */
  cwd?: string;
}

/** Usuario, host y carpeta de un prompt de shell Linux/Unix; `null` si no lo parece. */
export function parseShellPrompt(prompt: string): ShellPlace | null {
  const s = prompt.trim();
  if (!/[$#%]$/.test(s)) return null;
  const at = /(?:^|[\s[(])([\w.-]+)@([\w.-]+)(?=[\s:\]])/.exec(s);
  if (at) {
    const rest = s.slice(at.index + at[0].length);
    // `user@host:~/dir$` trae la ruta completa. `[user@host dir]$` (RHEL) solo el último
    // tramo: vale si es `~` o `/`, que son inequívocos.
    const cwd = /^:\s*([~/][^$#%]*?)\s*\]?\s*[$#%]$/.exec(rest)?.[1] ?? /^\s+([~/])\s*\]?\s*[$#%]$/.exec(rest)?.[1];
    return { user: at[1], host: at[2], cwd };
  }
  const bare = /^([A-Za-z][\w.-]*):([~/][^\s$#]*)\s?[$#]$/.exec(s); // BusyBox, Alpine
  return bare ? { host: bare[1], cwd: bare[2] } : null;
}

/** Título que ponen por defecto bash en Debian y RHEL: `ops@srv01: /var/log`. */
export function parseTitle(title: string): ShellPlace | null {
  const m = /^([\w.-]+)@([\w.-]+):\s*([~/].*)$/.exec(title.trim());
  return m ? { user: m[1], host: m[2], cwd: m[3] } : null;
}

/** OSC 7: `file://srv01/var/log`. */
export function parseOsc7(data: string): ShellPlace | null {
  const m = /^file:\/\/([^/]*)(\/.*)$/.exec(data);
  if (!m) return null;
  try {
    return { host: m[1] || undefined, cwd: decodeURIComponent(m[2]) };
  } catch {
    return null;
  }
}

/** Mismo equipo, con o sin dominio. */
export const sameHost = (a: string, b: string) => a.split(".")[0].toLowerCase() === b.split(".")[0].toLowerCase();

// ---------- Rutas ----------

const PATH_COMMANDS = new Set(
  ("cd pushd rmdir ls ll la dir cat less more tail head vi vim nvim nano emacs view cp mv rm mkdir touch chmod chown chgrp tar grep egrep "
    + "zgrep find du file stat scp rsync source . sh bash zsh python python3 perl node ruby php diff ln zip unzip gzip gunzip xz bzip2 "
    + "zcat zless wc sort uniq awk sed tree tee md5sum sha256sum sudoedit code open install patch xdg-open").split(" "),
);
const DIR_ONLY = new Set(["cd", "pushd", "rmdir"]);
const WRAPPERS = new Set(["sudo", "doas", "env", "time", "nohup", "nice", "command", "exec", "watch", "xargs"]);

export interface PathToken {
  /** Carpeta escrita, con su `/` final (`""` = carpeta actual). */
  dir: string;
  /** Inicio del nombre que se está escribiendo. */
  name: string;
  dirsOnly: boolean;
}

/** La ruta que se está escribiendo al final de la línea, o `null` si ahí no va una ruta. */
export function pathToken(line: string): PathToken | null {
  let words: string[] = [];
  let word = "";
  let inWord = false;
  let plain = true;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (c === "\\") {
      if (i + 1 >= line.length) return null;
      word += line[++i];
      inWord = true;
    } else if (c === "'" || c === '"') {
      const end = line.indexOf(c, i + 1);
      if (end < 0) return null; // comillas abiertas: habría que escapar de otra forma
      word += line.slice(i + 1, end);
      i = end;
      inWord = true;
      plain = false;
    } else if (/\s/.test(c)) {
      if (inWord) words.push(word);
      word = "";
      inWord = false;
      plain = true;
    } else if ("|;&(".includes(c)) {
      words = [];
      word = "";
      inWord = false;
      plain = true;
    } else if (c === "<" || c === ">") {
      word = "";
      inWord = false;
      plain = true;
    } else {
      if ("$`*?[{".includes(c)) plain = false;
      word += c;
      inWord = true;
    }
  }
  if (!plain) return null;
  while (words.length && (WRAPPERS.has(words[0]) || /^\w+=/.test(words[0]) || (words[0].startsWith("-") && words.length > 1))) words.shift();
  const command = words[0];
  // `--config=/etc/x`
  const option = /^--?[\w-]+=(.*)$/.exec(word);
  if (option) word = option[1];
  else if (word.startsWith("-")) return null;
  // URL, `host:/ruta` de scp y `~usuario` no son rutas de este equipo.
  if (/^[^/]*:/.test(word) || /^~[^/]/.test(word) || word === "~") return null;
  const slash = word.lastIndexOf("/");
  if (slash < 0) {
    if (!command || !PATH_COMMANDS.has(command)) return null;
    if (!word && !DIR_ONLY.has(command)) return null;
  }
  return { dir: word.slice(0, slash + 1), name: word.slice(slash + 1), dirsOnly: !!command && DIR_ONLY.has(command) };
}

/** Ruta absoluta de la carpeta a listar, o `null` si no se sabe dónde está la shell. */
export function resolveDir(dir: string, cwd: string | undefined, home: string | undefined): string | null {
  const expand = (p: string) => (p === "~" || p.startsWith("~/") ? (home ? home.replace(/\/$/, "") + p.slice(1) || "/" : null) : p);
  if (dir.startsWith("/")) return dir;
  if (dir.startsWith("~")) return expand(dir);
  const base = cwd ? expand(cwd) : null;
  if (!base || !base.startsWith("/")) return null;
  return dir ? `${base.replace(/\/$/, "")}/${dir}` : base;
}

/** Un nombre con estos caracteres podría ejecutar algo o engañar a la vista: no se ofrece. */
const UNSAFE = /[\p{Cc}\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufffd]/u;
export const shellEscape = (s: string) => s.replace(/[\s!"#$&'()*;<>?[\\\]^`{|}~]/g, "\\$&");

// ---------- Sugerencias ----------

export type SuggestionKind = "host" | "vendor" | "dir" | "file";

export interface Suggestion {
  kind: SuggestionKind;
  /** Lo que se muestra: el comando entero, o el nombre del archivo. */
  text: string;
  /** Lo que se escribe al aceptarla (lo que falta). Nunca lleva Enter. */
  insert: string;
  /** Equipo de donde salió (solo `vendor`). */
  from?: string;
  destructive: boolean;
}

export interface HistoryScope {
  host: string;
  vendor: string;
  config: boolean;
}

/** Fabricantes que no identifican una sintaxis: su historial no se comparte entre equipos. */
const UNSHARED = new Set(["unknown", "local", ""]);

export function historySuggestions(line: string, entries: readonly HistoryEntry[], remote: readonly RemoteCommand[], scope: HistoryScope): Suggestion[] {
  if (line.trim().length < 2) return [];
  const seen = new Set<string>([line]);
  const take = (kind: "host" | "vendor", cmd: string, destructive: boolean, from?: string): Suggestion[] => {
    if (!cmd.startsWith(line) || seen.has(cmd)) return [];
    seen.add(cmd);
    return [{ kind, text: cmd, insert: cmd.slice(line.length), destructive, from }];
  };
  const own: Suggestion[] = [];
  for (let i = entries.length - 1; i >= 0 && own.length < 4; i--) {
    const e = entries[i];
    if (e.host === scope.host && e.config === scope.config) own.push(...take("host", e.cmd, e.destructive));
  }
  for (let i = 0; i < remote.length && own.length < 4; i++) own.push(...take("host", remote[i].cmd, remote[i].destructive));
  const others: Suggestion[] = [];
  if (!UNSHARED.has(scope.vendor)) {
    for (let i = entries.length - 1; i >= 0 && others.length < 3; i--) {
      const e = entries[i];
      if (e.host !== scope.host && e.vendor === scope.vendor && e.config === scope.config) {
        others.push(...take("vendor", e.cmd, e.destructive, e.label || e.host));
      }
    }
  }
  return [...own, ...others];
}

export function pathSuggestions(token: PathToken, entries: readonly Entry[]): Suggestion[] {
  const out: Suggestion[] = [];
  for (const e of entries) {
    if (out.length >= 5) break;
    // Un enlace puede apuntar a una carpeta: tras `cd` también se ofrece.
    if (token.dirsOnly && e.kind !== "dir" && e.kind !== "link") continue;
    if (!e.name.startsWith(token.name) || (e.name.startsWith(".") && !token.name.startsWith(".")) || UNSAFE.test(e.name)) continue;
    const dir = e.kind === "dir";
    const insert = shellEscape(e.name.slice(token.name.length)) + (dir ? "/" : "");
    if (insert) out.push({ kind: dir ? "dir" : "file", text: e.name + (dir ? "/" : ""), insert, destructive: false });
  }
  return out;
}

/** Orden final: lo usado en este equipo, rutas y lo usado en otros del mismo fabricante. */
export function merge(history: Suggestion[], paths: Suggestion[]): Suggestion[] {
  return [...history.filter((s) => s.kind === "host"), ...paths, ...history.filter((s) => s.kind === "vendor")].slice(0, 8);
}

/** El texto gris junto al cursor: la primera que no corte servicio ni borre datos. */
export const ghostOf = (items: readonly Suggestion[]) => items.find((s) => !s.destructive);

/** Hasta el final de la próxima palabra o tramo de ruta (Ctrl+→). */
export const nextWord = (insert: string) => /^\s*[^\s/]*\/?/.exec(insert)?.[0] || insert;

// ---------- Resultado del comando ----------

const REJECTED = /command not found|not recognized|invalid input|unrecognized command|unknown command|unknown action|bad command|syntax error|incomplete command|ambiguous command|wrong parameter|invalid command|expected end of command|no such command/i;
/** El equipo no entendió el comando: no vale la pena volver a ofrecerlo. */
export const wasRejected = (output: string) => REJECTED.test(output);
