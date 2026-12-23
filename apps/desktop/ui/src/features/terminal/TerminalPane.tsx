import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { asCmdError } from "../../ipc/error";
import {
  ackSession, closeSession, openSession, orderedWriter, resizeSession, writeSession,
  type CloseReason, type Fingerprint, type OpenedSession, type SessionEvent, type Target,
} from "../../ipc/session";
import { useDialogs } from "../dialogs/Dialogs";
import { useT, type Translate } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { useTheme } from "../theme/ThemeProvider";
import { LineTracker } from "../newtab/commandLine";
import { getUiSettings, setUiSettings, pasteLines, pasteNeedsConfirm, useUiSettings } from "../settings/uiSettings";
import { CompletionController, type CompletionView, type SessionInfo } from "../completion/controller";
import { CompletionOverlay } from "../completion/CompletionOverlay";
import { localHome, localList, sftpHome, sftpList } from "../../ipc/sftp";
import { historyRemote } from "../../ipc/history";
import { Modal, btn, btnPrimary } from "../../components/ui";

export interface PaneState {
  title?: string;
  /** Último fingerprint: la UI lo muestra en el idioma activo. */
  fingerprint?: Fingerprint;
  /** Datos de la conexión abierta (banner, huella, log); el texto lo arma la UI. */
  opened?: OpenedSession;
  closed?: string;
  /** La conexión se cayó sola (no `exit` ni cierre desde TermX): círculo rojo. */
  lost?: boolean;
  connecting?: boolean;
}

interface Props {
  target: Target;
  /** Nombre de la sesión (diálogo de confirmación al pegar). */
  name?: string;
  /** Host o puerto serie: identifica al equipo en el historial del autocompletado. */
  host?: string;
  /** Reconectar solo si la conexión se pierde (no tras `exit`). */
  autoReconnect: boolean;
  active: boolean;
  focused: boolean;
  onFocus: () => void;
  onState: (patch: PaneState) => void;
  /** Atajos de la app que xterm.js no debe tragarse. */
  onShortcut: (e: KeyboardEvent) => boolean;
  /** Multi-Exec en modo espejo: el teclado va a todos los destinos, no solo a este panel. */
  mirror?: (data: string) => void;
  /**
   * Terminal local: `describe` dice qué entendió TermX de la línea que se va escribiendo
   * (`null` = no es para TermX) y `open` la abre en una pestaña propia. Si `open` devuelve
   * `true`, la línea no llega a la shell (se cancela con Ctrl+C).
   */
  intercept?: {
    describe: (line: string) => { text: string; error?: boolean } | null;
    open: (line: string) => boolean;
  };
}

const ACK_EVERY = 128 * 1024;
const RETRY_DELAYS = [1, 2, 5, 10, 20]; // segundos

const reasonText = (tr: Translate, r: CloseReason, code: number | null) =>
  r === "exited" ? tr("terminal.closedExited", { code: code ?? "?" })
  : r === "connectionLost" ? tr("terminal.closedLost")
  : tr("terminal.closedLocal");

/**
 * Un panel = un xterm.js + una sesión SSH en Rust. El terminal (y su scrollback) vive
 * lo que vive el panel; la sesión se puede reabrir dentro con "Reconectar".
 */
/** Fuente del terminal: JetBrains Mono va incluida en la app; el resto son reservas del sistema. */
const TERMINAL_FONT = "'JetBrains Mono Variable', ui-monospace, 'Cascadia Mono', Menlo, Consolas, monospace";

/** Posición de la rejilla de caracteres dentro del panel. */
function gridOf(term: Terminal, host: HTMLElement) {
  const screen = (host.querySelector(".xterm-screen") ?? host).getBoundingClientRect();
  const box = host.getBoundingClientRect();
  return {
    left: screen.left - box.left, top: screen.top - box.top, cell: screen.width / term.cols, line: screen.height / term.rows,
    cols: term.cols, width: box.width, height: box.height,
  };
}

export function TerminalPane({ target, name, host: device, autoReconnect, active, focused, onFocus, onState, onShortcut, mirror, intercept }: Props) {
  const dialogs = useDialogs();
  const t = useT();
  const { def: themeDef } = useTheme();
  const themeRef = useRef(themeDef.terminal);
  themeRef.current = themeDef.terminal;
  const host = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  /** Texto que espera confirmación antes de pegarse (Ajustes › Terminal). */
  const [pasteAsk, setPasteAsk] = useState<string | null>(null);
  const [pasteNever, setPasteNever] = useState(false);
  const fitRef = useRef<FitAddon | null>(null);
  const webglRef = useRef<WebglAddon | null>(null);
  const sessionId = useRef<number | null>(null);
  const connectRef = useRef<() => void>(() => {});
  const cbs = useRef({ onState, onShortcut, tr: t, mirror, intercept, device });
  cbs.current = { onState, onShortcut, tr: t, mirror, intercept, device };
  const [completion, setCompletion] = useState<CompletionView | null>(null);
  const completionRef = useRef<CompletionController | null>(null);
  const [closed, setClosed] = useState<{ text: string; retryIn?: number } | null>(null);
  /** Terminal local: lo que TermX entendió de la línea en curso. */
  const [hint, setHint] = useState<{ text: string; error?: boolean } | null>(null);

  const [ui] = useUiSettings();
  const uiRef = useRef(ui);
  uiRef.current = ui;
  // Ajustes › Terminal en caliente.
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    term.options.fontSize = ui.fontSize;
    term.options.cursorStyle = ui.cursorStyle;
    term.options.cursorBlink = ui.cursorBlink;
    term.options.scrollback = ui.scrollback;
    if (host.current && host.current.offsetWidth > 0) fitRef.current?.fit();
  }, [ui.fontSize, ui.cursorStyle, ui.cursorBlink, ui.scrollback]);

  useEffect(() => {
    if (!ui.completion || mirror) completionRef.current?.reset();
  }, [ui.completion, mirror]);

  // Cambio de tema en caliente: xterm repinta con la paleta nueva.
  useEffect(() => {
    if (termRef.current) termRef.current.options.theme = themeDef.terminal;
  }, [themeDef]);

  useEffect(() => {
    const ui0 = getUiSettings();
    const term = new Terminal({
      cursorBlink: ui0.cursorBlink,
      fontFamily: TERMINAL_FONT,
      fontSize: ui0.fontSize,
      lineHeight: 1.15,
      cursorStyle: ui0.cursorStyle,
      scrollback: ui0.scrollback,
      theme: themeRef.current,
    });
    termRef.current = term;
    const fit = new FitAddon();
    fitRef.current = fit;
    term.loadAddon(fit);
    term.open(host.current!);
    fit.fit();
    // Solo en desarrollo o con VITE_TERMX_E2E=1: las pruebas E2E leen el buffer (con WebGL no
    // hay texto en el DOM).
    const devText = import.meta.env.DEV || import.meta.env.VITE_TERMX_E2E
      ? ((window as unknown as { __termxScreens?: Map<HTMLElement, () => string> }).__termxScreens ??= new Map())
      : null;
    devText?.set(host.current!, () => {
      const b = term.buffer.active;
      const lines: string[] = [];
      for (let i = 0; i < b.length; i++) lines.push(b.getLine(i)?.translateToString(true) ?? "");
      return lines.join("\n");
    });
    // Igual que el anterior: color de la primera celda de `needle` (pruebas del resaltado).
    const devColor = devText
      ? ((window as unknown as { __termxColors?: Map<HTMLElement, (n: string) => string | null> }).__termxColors ??= new Map())
      : null;
    devColor?.set(host.current!, (needle: string) => {
      const b = term.buffer.active;
      for (let i = b.length - 1; i >= 0; i--) {
        const line = b.getLine(i);
        const x = line?.translateToString(true).indexOf(needle) ?? -1;
        if (line && x >= 0) {
          const cell = line.getCell(x);
          if (!cell) return null;
          return cell.isFgDefault() ? "default" : `${cell.isFgPalette() ? "p" : "rgb"}${cell.getFgColor()}${cell.isBold() ? "b" : ""}`;
        }
      }
      return null;
    });
    // Sesión abierta y último fingerprint, para el autocompletado.
    let live: { id: number; protocol: string } | null = null;
    let fp: Fingerprint | undefined;
    const info = (): SessionInfo | null => live && {
      ...live,
      host: target.kind === "local" ? "local" : cbs.current.device ?? "",
      vendor: fp?.vendor ?? "unknown",
      hostname: fp?.hostname ?? null,
      config: fp?.mode === "config",
    };
    const suggestions = new CompletionController(term, {
      enabled: () => uiRef.current.completion,
      remote: () => uiRef.current.completionPaths,
      session: info,
      home: (s) => (s.protocol === "local" ? localHome() : sftpHome(s.id)),
      list: async (s, dir) => (await (s.protocol === "local" ? localList(dir) : sftpList(s.id, dir))).entries,
      shellHistory: (s) => historyRemote(s.id),
      render: setCompletion,
    });
    completionRef.current = suggestions;
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      if (suggestions.onKey(e)) { e.preventDefault(); return false; }
      return !cbs.current.onShortcut(e);
    });

    let disposed = false;
    let generation = 0;
    let retry = 0;
    let retryTimer: number | undefined;
    // Credenciales que hubo que preguntar: se reutilizan al reconectar.
    let asked: { username?: string; password?: string } = {};
    let phase: "connecting" | "open" | "closed" = "connecting";

    const connect = async () => {
      window.clearTimeout(retryTimer);
      const gen = ++generation;
      phase = "connecting";
      fp = undefined;
      setClosed(null);
      cbs.current.onState({ connecting: true, closed: undefined, lost: false });
      let pendingAck = 0;
      let ackTimer: number | undefined;
      const flushAck = () => {
        window.clearTimeout(ackTimer);
        ackTimer = undefined;
        if (pendingAck > 0 && sessionId.current !== null && gen === generation) {
          void ackSession(sessionId.current, pendingAck);
        }
        pendingAck = 0;
      };
      const onData = (bytes: Uint8Array) => {
        if (gen !== generation) return;
        const n = bytes.length;
        // Control de flujo: se confirma cuando xterm.js terminó de procesar el lote.
        term.write(bytes, () => {
          pendingAck += n;
          if (pendingAck >= ACK_EVERY) flushAck();
          else if (ackTimer === undefined) ackTimer = window.setTimeout(flushAck, 30);
        });
      };
      const onEvent = (ev: SessionEvent) => {
        if (disposed || gen !== generation) return;
        if (ev.type === "fingerprint") {
          fp = ev.fingerprint;
          cbs.current.onState({ fingerprint: ev.fingerprint });
          return;
        }
        flushAck();
        suggestions.closed(ev.reason === "connectionLost");
        live = null;
        sessionId.current = null;
        phase = "closed";
        const text = reasonText(cbs.current.tr, ev.reason, ev.exitStatus);
        term.writeln(`\r\n\x1b[2m[${text}]\x1b[0m`);
        cbs.current.onState({ closed: text, connecting: false, lost: ev.reason === "connectionLost" });
        if (ev.reason === "connectionLost" && autoReconnect && retry < RETRY_DELAYS.length) {
          const delay = RETRY_DELAYS[retry++];
          setClosed({ text, retryIn: delay });
          retryTimer = window.setTimeout(() => void connect(), delay * 1000);
        } else if (ev.reason !== "local") {
          setClosed({ text });
        }
      };

      let t: Target = target;
      if (t.kind === "profile") t = { ...t, ...asked };
      for (;;) {
        try {
          const opened = await openSession(t, term.cols, term.rows, onData, onEvent);
          if (disposed || gen !== generation) {
            void closeSession(opened.id);
            return;
          }
          sessionId.current = opened.id;
          live = { id: opened.id, protocol: opened.protocol };
          suggestions.connected();
          phase = "open";
          retry = 0;
          const tr = cbs.current.tr;
          cbs.current.onState({ connecting: false, opened });
          if (opened.logError) term.writeln(`\x1b[33m[${tr("terminal.logFailed", { error: opened.logError })}]\x1b[0m`);
          for (const f of opened.tunnelErrors) {
            term.writeln(`\x1b[33m[${tr("terminal.tunnelFailed", { error: `${f.tunnel}: ${errorText(tr, f.error)}` })}]\x1b[0m`);
          }
          if (focused) term.focus();
          return;
        } catch (err) {
          if (disposed || gen !== generation) return;
          const e = asCmdError(err);
          const tr = cbs.current.tr;
          // Lo que falta se pregunta y se reintenta sin cerrar la pestaña.
          if (t.kind === "profile" && e.code === "vaultLocked") {
            if (await dialogs.unlockVault(tr("terminal.vaultNeeded"))) continue;
          } else if (t.kind === "profile" && e.code === "needsUsername") {
            const u = await dialogs.prompt({ title: tr("terminal.usernameTitle"), label: tr("terminal.usernameLabel") });
            if (u) { asked = { ...asked, username: u }; t = { ...t, username: u }; continue; }
          } else if (t.kind === "quick" && e.code === "needsUsername") {
            // Línea de comando sin usuario (`ssh 10.0.0.1`).
            const u = await dialogs.prompt({ title: tr("terminal.usernameTitle"), label: tr("terminal.usernameLabel") });
            if (u) { t = { ...t, user: u }; continue; }
          } else if (t.kind === "quick" && (t.protocol ?? "ssh") === "ssh" && (!t.auth || t.auth.kind === "password")
            && (e.code === "needsPassword" || (e.code === "authRejected" && asked.password))) {
            // Conexión rápida sin contraseña escrita: se pregunta aquí y no queda en ningún sitio.
            const p = await dialogs.prompt({
              title: tr("terminal.passwordTitle"),
              label: e.code === "authRejected" ? tr("terminal.passwordRejected") : tr("terminal.passwordLabel"),
              secret: true,
            });
            if (p !== null) { asked = { ...asked, password: p }; t = { ...t, auth: { kind: "password", password: p } }; continue; }
          } else if (t.kind === "profile" && (e.code === "needsPassword" || (e.code === "authRejected" && asked.password))) {
            const p = await dialogs.prompt({
              title: tr("terminal.passwordTitle"),
              label: e.code === "authRejected" ? tr("terminal.passwordRejected") : tr("terminal.passwordLabel"),
              secret: true,
            });
            if (p !== null) { asked = { ...asked, password: p }; t = { ...t, password: p }; continue; }
          }
          phase = "closed";
          const msg = errorText(tr, e);
          term.writeln(`\x1b[31m${tr("terminal.connectFailed", { error: msg })}\x1b[0m`);
          cbs.current.onState({ connecting: false, closed: msg });
          setClosed({ text: msg });
          return;
        }
      }
    };
    connectRef.current = () => {
      if (phase === "connecting") return;
      if (sessionId.current !== null) void closeSession(sessionId.current);
      sessionId.current = null;
      retry = 0;
      void connect();
    };
    void connect();

    // Una cola por sesión abierta: si se reconecta, la sesión nueva tiene la suya.
    let writer: { id: number; write: (data: string) => void } | null = null;
    const tracker = target.kind === "local" ? new LineTracker() : null;
    const input = term.onData((data) => {
      const id = sessionId.current;
      if (id !== null) {
        if (cbs.current.mirror) { suggestions.reset(); cbs.current.mirror(data); return; }
        if (writer?.id !== id) writer = { id, write: orderedWriter((d) => writeSession(id, d)) };
        suggestions.onInput(data);
        const ic = cbs.current.intercept;
        if (tracker && ic) {
          const done = tracker.feed(data);
          if (done) {
            setHint(null);
            // La shell ya tiene la línea escrita: Ctrl+C la descarta y vuelve al prompt.
            if (done.line !== null && ic.open(done.line)) { writer.write("\x03"); return; }
          } else {
            const line = tracker.current();
            setHint(line === null ? null : ic.describe(line));
          }
        }
        writer.write(data);
      } else if (phase === "closed" && data === "\r") connectRef.current(); // Enter reconecta
    });
    // Copiar al seleccionar (Ajustes › Terminal).
    const selection = term.onSelectionChange(() => {
      const text = term.getSelection();
      if (uiRef.current.copyOnSelect && text) void navigator.clipboard?.writeText(text).catch(() => {});
    });
    // Pegar con clic derecho (Ajustes › Terminal). Si está apagado, el menú normal del sistema.
    const el = host.current!;
    const onContext = (e: MouseEvent) => {
      if (!uiRef.current.rightClickPaste) return;
      e.preventDefault();
      void navigator.clipboard?.readText().then((text) => { if (text) pasteOrAsk(text); }).catch(() => {});
    };
    el.addEventListener("contextmenu", onContext);
    // Pegar mucho texto (o varias líneas) pide confirmación mostrando lo que se va a pegar,
    // como MobaXterm. Se intercepta antes de que el evento llegue a xterm.js.
    const pasteOrAsk = (text: string) => {
      if (uiRef.current.pasteConfirm && pasteNeedsConfirm(text, uiRef.current.pasteConfirmLines)) setPasteAsk(text);
      else term.paste(text);
    };
    const onPaste = (e: ClipboardEvent) => {
      const text = e.clipboardData?.getData("text/plain") ?? "";
      if (!text || !uiRef.current.pasteConfirm || !pasteNeedsConfirm(text, uiRef.current.pasteConfirmLines)) return;
      e.preventDefault();
      e.stopPropagation();
      setPasteAsk(text);
    };
    el.addEventListener("paste", onPaste, true);
    const resize = term.onResize(({ cols, rows }) => {
      if (sessionId.current !== null) void resizeSession(sessionId.current, cols, rows);
    });
    // Una pestaña oculta (display: none) mide 0×0: ajustar ahí encogería el terminal y
    // mandaría al equipo un PTY de pocas columnas (su salida llegaría partida). Se ajusta
    // al volver a verse (efecto de `active`).
    const observer = new ResizeObserver(() => {
      const el = host.current;
      if (el && el.offsetWidth > 0 && el.offsetHeight > 0) fit.fit();
    });
    observer.observe(host.current!);

    return () => {
      disposed = true;
      window.clearTimeout(retryTimer);
      suggestions.dispose();
      completionRef.current = null;
      observer.disconnect();
      input.dispose();
      resize.dispose();
      selection.dispose();
      el.removeEventListener("contextmenu", onContext);
      el.removeEventListener("paste", onPaste, true);
      if (sessionId.current !== null) void closeSession(sessionId.current);
      devText?.delete(host.current!);
      devColor?.delete(host.current!);
      webglRef.current = null;
      term.dispose();
    };
    // La sesión vive lo que vive el panel: no se reabre si cambian los callbacks.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target]);

  // WebGL solo en la pestaña visible: cada contexto cuesta varios MB (atlas de glifos) y el
  // navegador limita cuántos hay a la vez. Las pestañas ocultas usan el renderizador DOM,
  // que no pinta nada mientras no se ven.
  useEffect(() => {
    const term = termRef.current;
    if (!term) return;
    if (active && !webglRef.current) {
      try {
        const webgl = new WebglAddon();
        webgl.onContextLoss(() => {
          webgl.dispose();
          webglRef.current = null;
        });
        term.loadAddon(webgl);
        webglRef.current = webgl;
      } catch {
        // Sin WebGL (VM, drivers, WebKitGTK): xterm sigue con el renderizador DOM.
      }
    } else if (!active && webglRef.current) {
      webglRef.current.dispose();
      webglRef.current = null;
    }
    if (active) fitRef.current?.fit();
    if (active && focused) term.focus();
  }, [active, focused]);

  return (
    <div data-pane-focused={active && focused ? "" : undefined}
      className={`relative min-h-0 min-w-0 flex-1 bg-ink-950 ${focused ? (mirror ? "ring-2 ring-inset ring-amber-500/70" : "ring-1 ring-inset ring-brand-500/30") : ""}`}
      onMouseDown={onFocus}>
      <div ref={host} className="h-full w-full" />
      {completion && active && focused && !closed && termRef.current && host.current && (
        <CompletionOverlay view={completion} grid={gridOf(termRef.current, host.current)}
          font={{ family: TERMINAL_FONT, size: ui.fontSize }} onChoose={(i) => completionRef.current?.choose(i)} />
      )}
      {hint && !closed && (
        <div data-testid="local-hint"
          className={`pointer-events-none absolute bottom-3 left-3 right-3 mx-auto w-fit max-w-full truncate rounded-md border px-3 py-1.5 text-xs shadow-lg shadow-black/40 backdrop-blur ${hint.error ? "border-red-500/40 bg-red-950/80 text-red-200" : "border-brand-500/40 bg-ink-900/90 text-ink-200"}`}>
          {hint.text}
        </div>
      )}
      {closed && (
        <div className="absolute bottom-4 right-4 z-10 flex items-center gap-3 rounded-lg border border-ink-700/80 bg-ink-900/90 px-3.5 py-2.5 text-sm shadow-xl shadow-black/50 backdrop-blur">
          <span className="text-ink-300">
            {closed.text}
            {closed.retryIn !== undefined && t("terminal.retryIn", { s: closed.retryIn })}
          </span>
          <button className="rounded-md bg-brand-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-brand-500"
            onClick={() => connectRef.current()}>{t("terminal.reconnect")}</button>
        </div>
      )}
      {pasteAsk !== null && (
        <Modal title={t("paste.title", { lines: pasteLines(pasteAsk), session: name ?? "" })} onClose={() => { setPasteAsk(null); termRef.current?.focus(); }} wide>
          <div className="space-y-3 text-sm" data-testid="paste-confirm">
            <p className="text-ink-300">{t("paste.body", { chars: pasteAsk.length })}</p>
            <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-all rounded-md border border-ink-800 bg-ink-950 p-3 font-mono text-xs leading-5 text-ink-100">{pasteAsk}</pre>
            <div className="flex items-center justify-end gap-2">
              <label className="mr-auto flex items-center gap-2 text-xs text-ink-400">
                <input type="checkbox" checked={pasteNever} onChange={(e) => setPasteNever(e.target.checked)} data-testid="paste-never" />
                {t("paste.never")}
              </label>
              <button className={btn} onClick={() => { setPasteAsk(null); termRef.current?.focus(); }}>{t("common.cancel")}</button>
              <button className={btnPrimary} autoFocus data-testid="paste-ok"
                onClick={() => {
                  const text = pasteAsk;
                  setPasteAsk(null);
                  if (pasteNever) setUiSettings({ pasteConfirm: false });
                  termRef.current?.paste(text);
                  termRef.current?.focus();
                }}>
                {t("paste.ok")}
              </button>
            </div>
          </div>
        </Modal>
      )}
    </div>
  );
}
