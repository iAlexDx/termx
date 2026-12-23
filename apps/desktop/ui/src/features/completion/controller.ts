// Autocompletado de una terminal: mira la pantalla de xterm.js, decide qué ofrecer y escribe
// lo que falta al aceptar. Nunca envía Enter.
//
// Equipos de red: el historial no necesita hablar con el equipo. Las rutas y el historial de
// la shell sí usan un canal SFTP, que algunos equipos rechazan cortando la conexión; por eso
// solo se abre si la sesión es SSH, el fingerprint dice Linux y el prompt es de una shell.
import type { IDisposable, IMarker, Terminal } from "@xterm/xterm";
import type { RemoteCommand } from "../../ipc/history";
import type { Entry } from "../../ipc/sftp";
import {
  ghostOf, historySuggestions, looksLikePrompt, merge, nextWord, parseOsc7, parseShellPrompt, parseTitle, pathSuggestions, pathToken,
  resolveDir, sameHost, wasRejected, type HistoryScope, type ShellPlace, type Suggestion,
} from "./engine.ts";
import { commandHistory } from "./history.ts";

/** Lo que el controlador necesita saber de la sesión en este momento. */
export interface SessionInfo {
  id: number;
  protocol: string;
  /** Host o puerto de la sesión; `local` en la terminal local. */
  host: string;
  vendor: string;
  hostname: string | null;
  config: boolean;
}

export interface CompletionDeps {
  enabled: () => boolean;
  /** Rutas e historial del servidor (Ajustes › Terminal). */
  remote: () => boolean;
  session: () => SessionInfo | null;
  /** Carpeta de inicio y contenido de una carpeta, donde corre la shell. */
  home: (s: SessionInfo) => Promise<string>;
  list: (s: SessionInfo, dir: string) => Promise<Entry[]>;
  shellHistory: (s: SessionInfo) => Promise<RemoteCommand[]>;
  render: (view: CompletionView | null) => void;
}

export interface CompletionView {
  items: Suggestion[];
  /** -1: ninguna elegida en la lista. */
  selected: number;
  ghost: string;
  /** Celda del cursor. */
  col: number;
  row: number;
}

/** Servidores que cortaron la conexión al abrir el canal SFTP: no se vuelve a intentar. */
const NO_SFTP_KEY = "termx.completion.nosftp";
export const noSftp = {
  read(): string[] {
    try {
      const v = JSON.parse(localStorage.getItem(NO_SFTP_KEY) ?? "[]");
      return Array.isArray(v) ? v : [];
    } catch {
      return [];
    }
  },
  add(host: string) {
    localStorage.setItem(NO_SFTP_KEY, JSON.stringify([...new Set([...noSftp.read(), host])]));
  },
  remove(host: string) {
    localStorage.setItem(NO_SFTP_KEY, JSON.stringify(noSftp.read().filter((h) => h !== host)));
  },
  clear() {
    localStorage.removeItem(NO_SFTP_KEY);
  },
};

/** Cuánto se espera el eco antes de fiarse de lo que hay en pantalla. */
const ECHO_WAIT = 1000;
/** Tras Tab, flechas o borrar palabra: lo que tarda la shell en redibujar. */
const SETTLE = 120;
/** Un corte en este plazo tras abrir el canal se atribuye al canal. */
const PROBE_GRACE = 3000;

interface Ran {
  prompt: string;
  marker: IMarker;
  /** Lo que se veía al pulsar Enter (el eco de las últimas teclas puede faltar). */
  early: string | null;
  scope: HistoryScope;
  label: string;
  cmd: string | null;
  timer?: number;
}

export class CompletionController {
  /** Texto del prompt de la línea en curso; `null` = no se está escribiendo un comando. */
  private prompt: string | null = null;
  /** Se empezó a escribir sin un prompt a la vista: nada hasta el próximo Enter. */
  private blocked = false;
  /** Lo que debería verse cuando llegue el eco; `null` = lo decide la shell. */
  private expected: string | null = null;
  private lastInput = 0;
  /** Oculto (Esc, o el usuario navega el historial de la shell con ↑) hasta la próxima letra. */
  private hidden = false;
  private line: string | null = null;
  private view: CompletionView | null = null;
  private timer: number | undefined;
  private ran: Ran | null = null;

  /** Carpeta anunciada por la shell desde el último Enter. */
  private announced: ShellPlace | null = null;
  /** Primera shell de la sesión: dentro de un `ssh` a otro equipo las rutas serían las de este. */
  private origin: { host?: string; user?: string } | null = null;
  /** Primer hostname de la sesión, para separar el historial de los equipos a los que se salta. */
  private firstHostname: string | null = null;
  private channel: "unknown" | "opening" | "ok" | "failed" = "unknown";
  private probe: { host: string; timer: number } | null = null;
  private homeDir: string | undefined;
  private remoteHistory: RemoteCommand[] = [];
  private dirs = new Map<string, Entry[] | "loading" | "failed">();
  private epoch = 0;
  private readonly subs: IDisposable[];
  private readonly term: Terminal;
  private readonly deps: CompletionDeps;

  constructor(term: Terminal, deps: CompletionDeps) {
    this.term = term;
    this.deps = deps;
    this.subs = [
      term.onWriteParsed(() => this.onParsed()),
      term.onTitleChange((t) => { this.announced = parseTitle(t) ?? this.announced; }),
      term.parser.registerOscHandler(7, (d) => { this.announced = parseOsc7(d) ?? this.announced; return false; }),
      term.onScroll(() => this.view && this.update()),
      term.onResize(() => this.hide()),
    ];
  }

  dispose() {
    this.flushRan();
    this.endProbe(false);
    window.clearTimeout(this.timer);
    this.subs.forEach((s) => s.dispose());
    this.hide();
  }

  /** Conexión nueva en el mismo panel. */
  connected() {
    this.reset();
    this.epoch++;
    this.announced = null;
    this.origin = null;
    this.firstHostname = null;
    this.channel = "unknown";
    this.homeDir = undefined;
    this.remoteHistory = [];
    this.dirs.clear();
  }

  closed(lost: boolean) {
    this.flushRan();
    this.endProbe(lost);
    this.reset();
  }

  reset() {
    this.prompt = null;
    this.blocked = false;
    this.expected = null;
    this.hide();
  }

  // ---------- Teclado ----------

  /** Tecla antes de que la vea xterm.js. `true` = consumida (no llega al equipo). */
  onKey(e: KeyboardEvent): boolean {
    const v = this.view;
    if (!v || e.metaKey || e.isComposing) return false;
    // Con teclas aún sin eco no se sabe qué falta por escribir: la tecla sigue su camino.
    const line = this.current();
    if (line === null || line !== this.line || (this.expected !== null && this.expected !== line)) return false;
    const plain = !e.ctrlKey && !e.altKey && !e.shiftKey;
    const chosen = v.items[v.selected] as Suggestion | undefined;
    const ghost = chosen ?? ghostOf(v.items);
    if ((e.key === "ArrowRight" || e.key === "End") && plain && ghost) return this.accept(ghost.insert);
    if (e.key === "ArrowRight" && (e.ctrlKey || e.altKey) && !e.shiftKey && ghost) return this.accept(nextWord(ghost.insert));
    if (e.key === "ArrowDown" && plain) return this.select(Math.min(v.selected + 1, v.items.length - 1));
    // Sin nada elegido, ↑ es el historial de la propia shell o del equipo.
    if (e.key === "ArrowUp" && plain && chosen) return this.select(v.selected - 1);
    if ((e.key === "Enter" || e.key === "Tab") && plain && chosen) return this.accept(chosen.insert);
    if (e.key === "Delete" && e.shiftKey && chosen && (chosen.kind === "host" || chosen.kind === "vendor")) {
      this.remoteHistory = this.remoteHistory.filter((c) => c.cmd !== chosen.text);
      void commandHistory.remove(chosen.text).then(() => this.update());
      return true;
    }
    if (e.key === "Escape" && plain) {
      this.hidden = true;
      this.hide();
      return !!chosen; // sin elegir nada, Esc también llega al equipo (vi)
    }
    return false;
  }

  choose(index: number) {
    const item = this.view?.items[index];
    const line = this.current();
    if (item && line !== null && line === this.line && (this.expected === null || this.expected === line)) this.accept(item.insert);
    this.term.focus();
  }

  private accept(insert: string): true {
    this.hide();
    // Pasa por onData como si se tecleara: mismo orden de escritura que el resto.
    this.term.input(insert, true);
    return true;
  }

  private select(i: number): true {
    if (this.view) this.show({ ...this.view, selected: i, ghost: (this.view.items[i] ?? ghostOf(this.view.items))?.insert ?? "" });
    return true;
  }

  /** Datos del teclado justo antes de enviarse al equipo. */
  onInput(raw: string) {
    if (!this.deps.enabled() || this.term.buffer.active.type === "alternate") { this.reset(); return; }
    const data = raw.replace(/\x1b\[20[01]~/g, ""); // pegado entre corchetes
    if (data === "\r") { this.onEnter(); return; }
    if (/[\r\n]/.test(data)) {
      this.reset();
      this.blocked = !/[\r\n]$/.test(data);
      return;
    }
    // Respuestas automáticas de xterm.js (posición del cursor, foco, ratón): no son teclas.
    if (/^\x1b(\[(<|M|I$|O$|\?|>|\d+;\d+R|\d*n)|\]|P)/.test(data)) return;
    if (data === "\x03" || data === "\x04" || data === "\x1a") { this.reset(); return; }

    if (this.prompt === null) {
      if (this.blocked) return;
      this.flushRan();
      const text = this.lineText();
      if (text === null || !looksLikePrompt(text)) { this.blocked = true; return; }
      this.prompt = text;
      this.expected = "";
      void commandHistory.load();
    }
    this.lastInput = Date.now();
    if (!/[\x00-\x1f\x7f]/.test(data)) {
      this.hidden = false;
      if (this.expected !== null) this.expected += data;
    } else if ((data === "\x7f" || data === "\b") && this.expected) {
      this.expected = this.expected.slice(0, -1);
    } else {
      this.expected = null;
      if (/^\x1b(\[|O)[AB]$/.test(data) || data === "\x10" || data === "\x0e") this.hidden = true;
    }
  }

  // ---------- Pantalla ----------

  /** Primera fila de la línea lógica (una línea larga ocupa varias filas). */
  private startRow(row: number): number {
    const b = this.term.buffer.active;
    while (row > 0 && b.getLine(row)?.isWrapped) row--;
    return row;
  }

  /** Texto de la línea lógica hasta el cursor. */
  private lineText(): string | null {
    const b = this.term.buffer.active;
    if (b.type === "alternate") return null;
    const row = b.baseY + b.cursorY;
    let text = "";
    for (let y = this.startRow(row); y < row; y++) text += b.getLine(y)?.translateToString(false) ?? "";
    return text + (b.getLine(row)?.translateToString(false, 0, b.cursorX) ?? "");
  }

  /** Comando escrito hasta el cursor, si el cursor está al final. */
  private current(): string | null {
    const b = this.term.buffer.active;
    if (this.prompt === null || b.viewportY !== b.baseY) return null;
    const text = this.lineText();
    if (text === null || !text.startsWith(this.prompt)) return null;
    const row = b.baseY + b.cursorY;
    // A la derecha puede haber un prompt derecho de zsh (separado), pero no texto pegado:
    // sería el resto del comando o la sugerencia de la propia shell (fish, PSReadLine).
    if (b.getLine(row)?.translateToString(false, b.cursorX, b.cursorX + 2).trim() || b.getLine(row + 1)?.isWrapped) return null;
    return text.slice(this.prompt.length);
  }

  private onParsed() {
    if (this.ran && this.ran.cmd === null) this.readRan(false);
    if (this.prompt !== null) this.update();
  }

  private update() {
    window.clearTimeout(this.timer);
    const line = this.hidden ? null : this.current();
    if (line === null) { this.hide(); return; }
    const wait = this.expected === null ? SETTLE : this.expected === line ? 0 : ECHO_WAIT;
    const left = wait - (Date.now() - this.lastInput);
    if (left > 0) {
      this.timer = window.setTimeout(() => this.update(), left);
      return;
    }
    // La shell cambió la línea por su cuenta (Tab, abreviaturas): vale lo que se ve.
    this.expected = line;
    const items = this.suggest(line);
    if (!items.length) { this.hide(); return; }
    const b = this.term.buffer.active;
    const keep = line === this.line && this.view ? items.findIndex((s) => s.text === this.view?.items[this.view.selected]?.text) : -1;
    this.line = line;
    this.show({ items, selected: keep, ghost: (items[keep] ?? ghostOf(items))?.insert ?? "", col: b.cursorX, row: b.cursorY });
  }

  private show(v: CompletionView) {
    this.view = v;
    this.deps.render(v);
  }

  private hide() {
    window.clearTimeout(this.timer);
    this.line = null;
    if (!this.view) return;
    this.view = null;
    this.deps.render(null);
  }

  // ---------- Qué ofrecer ----------

  private scope(s: SessionInfo): HistoryScope {
    this.firstHostname ??= s.hostname;
    const jumped = s.hostname && this.firstHostname && !sameHost(s.hostname, this.firstHostname);
    return { host: jumped ? `${s.host} › ${s.hostname}` : s.host, vendor: s.protocol === "local" && !jumped ? "local" : s.vendor, config: s.config };
  }

  private suggest(line: string): Suggestion[] {
    const s = this.deps.session();
    if (!s) return [];
    const place = this.place(s);
    if (place) this.locate(s);
    const history = historySuggestions(line, commandHistory.entries(), place ? this.remoteHistory : [], this.scope(s));
    return merge(history, place ? this.paths(s, line, place) : []);
  }

  /** Dónde está la shell, solo si se pueden pedir rutas sin riesgo; si no, `null`. */
  private place(s: SessionInfo): ShellPlace | null {
    if (!this.deps.remote() || this.prompt === null) return null;
    if (s.protocol !== "local" && !(s.protocol === "ssh" && s.vendor === "linux")) return null;
    const shown = parseShellPrompt(this.prompt);
    const said = this.announced;
    if (!shown && !said) return null;
    // Un título viejo de otro equipo no cuenta.
    const trusted = said && (!shown?.host || !said.host || sameHost(said.host, shown.host)) ? said : null;
    const place = { host: shown?.host ?? trusted?.host, user: shown?.user ?? trusted?.user, cwd: trusted?.cwd ?? shown?.cwd };
    this.origin ??= { host: place.host, user: place.user };
    if (place.host && this.origin.host && !sameHost(place.host, this.origin.host)) return null;
    return place;
  }

  private home(place: ShellPlace): string | undefined {
    // Tras `sudo -i` o `su`, `~` es la carpeta de otro usuario.
    if (!place.user || place.user === this.origin?.user) return this.homeDir;
    return place.user === "root" ? "/root" : `/home/${place.user}`;
  }

  private paths(s: SessionInfo, line: string, place: ShellPlace): Suggestion[] {
    const token = pathToken(line);
    if (!token || this.channel !== "ok") return [];
    const dir = resolveDir(token.dir, place.cwd, this.home(place));
    if (!dir) return [];
    const known = this.dirs.get(dir);
    if (Array.isArray(known)) return pathSuggestions(token, known);
    if (!known) {
      const epoch = this.epoch;
      this.dirs.set(dir, "loading");
      this.deps.list(s, dir).then(
        (entries) => { if (epoch === this.epoch) { this.dirs.set(dir, entries); if (this.prompt !== null) this.update(); } },
        () => { if (epoch === this.epoch) this.dirs.set(dir, "failed"); },
      );
    }
    return [];
  }

  /** La primera vez que se escribe en una shell: carpeta de inicio e historial del servidor. */
  private locate(s: SessionInfo) {
    if (this.channel !== "unknown") return;
    const remote = s.protocol !== "local";
    if (remote && noSftp.read().includes(s.host)) { this.channel = "failed"; return; }
    this.channel = "opening";
    if (remote) {
      // Se apunta antes de abrir: si el servidor corta la conexión, la próxima vez no se intenta.
      noSftp.add(s.host);
      this.probe = { host: s.host, timer: window.setTimeout(() => this.endProbe(false), PROBE_GRACE) };
    }
    const epoch = this.epoch;
    this.deps.home(s).then(
      async (home) => {
        if (epoch !== this.epoch) return;
        this.homeDir = home;
        this.channel = "ok";
        if (this.prompt !== null) this.update();
        const history = remote ? await this.deps.shellHistory(s).catch(() => []) : [];
        if (epoch !== this.epoch) return;
        this.remoteHistory = history;
        if (this.prompt !== null) this.update();
      },
      () => { if (epoch === this.epoch) this.channel = "failed"; },
    );
  }

  private endProbe(lost: boolean) {
    if (!this.probe) return;
    window.clearTimeout(this.probe.timer);
    if (!lost) noSftp.remove(this.probe.host);
    this.probe = null;
  }

  // ---------- Comando ejecutado ----------

  private onEnter() {
    const { prompt } = this;
    const s = this.deps.session();
    this.flushRan();
    if (prompt !== null && s) {
      const b = this.term.buffer.active;
      const row = b.baseY + b.cursorY;
      const marker = this.term.registerMarker(this.startRow(row) - row);
      const text = this.lineText();
      const early = text?.startsWith(prompt) ? text.slice(prompt.length) : null;
      if (marker) {
        const ran: Ran = { prompt, marker, early, scope: this.scope(s), label: s.hostname ?? "", cmd: null };
        ran.timer = window.setTimeout(() => this.readRan(true), 1500);
        this.ran = ran;
      }
    }
    this.reset();
    this.announced = null;
    // El comando pudo crear o borrar archivos.
    this.dirs.clear();
  }

  /** Lee la línea ejecutada cuando el cursor ya pasó a la siguiente (con todo su eco). */
  private readRan(force: boolean) {
    const r = this.ran;
    if (!r || r.cmd !== null) return;
    const b = this.term.buffer.normal;
    let late: string | null = null;
    if (!r.marker.isDisposed && r.marker.line >= 0) {
      let end = r.marker.line;
      let text = b.getLine(end)?.translateToString(false) ?? "";
      while (b.getLine(end + 1)?.isWrapped) text += b.getLine(++end)?.translateToString(false) ?? "";
      if (!force && b.baseY + b.cursorY <= end) return;
      if (text.startsWith(r.prompt)) late = text.slice(r.prompt.length).trimEnd();
      // Prompt derecho de zsh: separado del comando por espacios.
      if (late !== null && r.early && late.startsWith(r.early) && /^\s{2,}/.test(late.slice(r.early.length))) late = r.early;
    }
    r.cmd = late ?? r.early ?? "";
    window.clearTimeout(r.timer);
    // Un momento para ver si el equipo lo rechaza: un comando mal escrito no se recuerda.
    r.timer = window.setTimeout(() => this.flushRan(), 800);
  }

  private flushRan() {
    const r = this.ran;
    if (!r) return;
    if (r.cmd === null) this.readRan(true);
    this.ran = null;
    window.clearTimeout(r.timer);
    const b = this.term.buffer.normal;
    let output = "";
    if (!r.marker.isDisposed && r.marker.line >= 0) {
      for (let y = r.marker.line + 1; y <= r.marker.line + 5; y++) output += `${b.getLine(y)?.translateToString(true) ?? ""}\n`;
    }
    r.marker.dispose();
    if (r.cmd && !wasRejected(output)) void commandHistory.add({ cmd: r.cmd, ...r.scope, label: r.label });
  }
}
