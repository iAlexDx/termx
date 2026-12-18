import { useEffect, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import {
  closeSession,
  openSession,
  resizeSession,
  writeSession,
  type SessionEvent,
} from "../../ipc/session";
import type { ConnectTarget } from "../sessions/ConnectForm";

interface Props {
  target: ConnectTarget;
  active: boolean;
  onOpened: (info: string) => void;
  onStatus: (status: string) => void;
  onClosed: (reason: string) => void;
}

/** Una pestaña = un xterm.js conectado a una sesión de `termx-session` en Rust. */
export function TerminalTab({ target, active, onOpened, onStatus, onClosed }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const fitRef = useRef<FitAddon | null>(null);

  useEffect(() => {
    const term = new Terminal({
      cursorBlink: true,
      fontFamily: "ui-monospace, 'Cascadia Mono', Menlo, Consolas, monospace",
      fontSize: 14,
      scrollback: 10_000,
      theme: { background: "#0a0a0a" },
    });
    const fit = new FitAddon();
    fitRef.current = fit;
    term.loadAddon(fit);
    term.open(host.current!);
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      term.loadAddon(webgl);
    } catch {
      // Sin WebGL (VM, drivers): xterm sigue con el renderizador DOM.
    }
    fit.fit();

    let id: number | null = null;
    let disposed = false;
    const onEvent = (ev: SessionEvent) => {
      if (disposed) return; // sesión de una pestaña ya desmontada
      if (ev.type === "fingerprint") onStatus(ev.status.replace(/^TermX · /, ""));
      else {
        term.writeln(`\r\n\x1b[2m[sesión cerrada · exit ${ev.exitStatus ?? "?"}]\x1b[0m`);
        onClosed(`sesión cerrada (exit ${ev.exitStatus ?? "?"})`);
      }
    };

    openSession(
      { ...target, cols: term.cols, rows: term.rows },
      (bytes) => term.write(bytes),
      onEvent,
    )
      .then((opened) => {
        if (disposed) {
          void closeSession(opened.id);
          return;
        }
        id = opened.id;
        onOpened(`${opened.banner} · llave del host ${opened.hostFingerprint ?? "?"}`);
        term.focus();
      })
      .catch((err) => {
        if (disposed) return;
        term.writeln(`\x1b[31mNo se pudo conectar: ${err}\x1b[0m`);
        onClosed(String(err));
      });

    const input = term.onData((data) => {
      if (id !== null) void writeSession(id, data);
    });
    const resize = term.onResize(({ cols, rows }) => {
      if (id !== null) void resizeSession(id, cols, rows);
    });
    const observer = new ResizeObserver(() => fit.fit());
    observer.observe(host.current!);

    return () => {
      disposed = true;
      observer.disconnect();
      input.dispose();
      resize.dispose();
      if (id !== null) void closeSession(id);
      term.dispose();
    };
    // La sesión vive lo que vive la pestaña: no se reabre si cambian los callbacks.
  }, [target]);

  useEffect(() => {
    if (active) fitRef.current?.fit();
  }, [active]);

  return <div ref={host} className={`h-full w-full p-1 ${active ? "" : "hidden"}`} />;
}
