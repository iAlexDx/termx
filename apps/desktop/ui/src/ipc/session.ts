// Bindings de los comandos de sesión (src-tauri/src/commands/session.rs).
import { Channel, invoke } from "@tauri-apps/api/core";

export type SessionId = number;

export type Auth =
  | { kind: "password"; password: string }
  | { kind: "key"; path: string; passphrase?: string }
  | { kind: "agent" };

import type { Protocol, SerialSettings } from "./profiles";
import type { TunnelInfo } from "./tunnels";
import type { CmdError } from "./error";

export type Target =
  | {
      kind: "quick";
      protocol?: Protocol;
      host: string;
      port: number;
      user: string;
      /** SSH: obligatoria. Telnet: opcional (login automático). Serie: no aplica. */
      auth?: Auth;
      legacy: boolean;
      log: boolean;
      /** Sesión guardada usada como bastión (ProxyJump). */
      jumpId?: string;
      serial?: SerialSettings;
    }
  | { kind: "profile"; id: string; username?: string; password?: string }
  /** Shell del propio equipo. `shell`: id de `local_shells`; sin él, la predeterminada. */
  | { kind: "local"; shell?: string };

export interface Fingerprint {
  vendor: string;
  os: string;
  mode: string;
  hostname: string | null;
  confidence: number;
  /** Capa que decidió el fabricante. */
  vendorSource: "handshake" | "prompt" | "error_heuristic" | "manual" | null;
}

export type CloseReason = "exited" | "connectionLost" | "local";

export type SessionEvent =
  | { type: "fingerprint"; fingerprint: Fingerprint; status: string }
  | { type: "closed"; exitStatus: number | null; reason: CloseReason };

export interface OpenedSession {
  id: SessionId;
  protocol: Protocol;
  banner: string;
  /** Bastiones atravesados. */
  jumps: number;
  tunnels: TunnelInfo[];
  /** Túneles del perfil que no se pudieron abrir. */
  tunnelErrors: { tunnel: string; error: CmdError }[];
  hostFingerprint: string | null;
  logPath: string | null;
  logError: string | null;
}

export function openSession(
  target: Target,
  cols: number,
  rows: number,
  onData: (bytes: Uint8Array) => void,
  onEvent: (event: SessionEvent) => void,
): Promise<OpenedSession> {
  // La salida llega como ArrayBuffer (InvokeResponseBody::Raw): sin JSON ni base64.
  const data = new Channel<ArrayBuffer>();
  data.onmessage = (buf) => onData(new Uint8Array(buf));
  const events = new Channel<SessionEvent>();
  events.onmessage = onEvent;
  return invoke<OpenedSession>("open_session", {
    request: { target, cols, rows },
    onData: data,
    onEvent: events,
  });
}

export const writeSession = (id: SessionId, data: string) =>
  invoke<void>("write_session", { id, data });

export const resizeSession = (id: SessionId, cols: number, rows: number) =>
  invoke<void>("resize_session", { id, cols, rows });

/** Confirma bytes ya pintados por xterm.js: Rust deja de leer si hay demasiados en vuelo. */
export const ackSession = (id: SessionId, bytes: number) =>
  invoke<void>("ack_session", { id, bytes });

export const closeSession = (id: SessionId) => invoke<void>("close_session", { id });

/** Fija el fabricante de la sesión (capa 4 forzada). `null` = detección automática. */
export const sessionSetVendor = (id: SessionId, vendor: string | null) =>
  invoke<void>("session_set_vendor", { id, vendor });

/**
 * Escritura en orden. Cada `invoke` es asíncrono y Rust puede atender dos a la vez, así que
 * dos pulsaciones seguidas podían llegar cambiadas de orden («interfaec»). Aquí solo hay una
 * escritura en vuelo; lo que se teclea mientras tanto se junta y va en la siguiente.
 */
export function orderedWriter(send: (data: string) => Promise<unknown>): (data: string) => void {
  let pending = "";
  let busy = false;
  const flush = () => {
    if (busy || !pending) return;
    const data = pending;
    pending = "";
    busy = true;
    send(data).catch(() => {}).finally(() => { busy = false; flush(); });
  };
  return (data) => { pending += data; flush(); };
}

/** Botón Log: empieza (`on`) o para de grabar. Devuelve la ruta del log activo o `null`. */
export const sessionLog = (id: SessionId, on: boolean) => invoke<string | null>("session_log", { id, on });
