// Bindings tipados de los comandos de sesión (src-tauri/src/commands/session.rs).
// Fase 1: generarlos automáticamente (tauri-specta) en lugar de mantenerlos a mano.
import { Channel, invoke } from "@tauri-apps/api/core";

export type SessionId = number;

export type Auth =
  | { kind: "password"; password: string }
  | { kind: "key"; path: string; passphrase?: string };

export interface ConnectRequest {
  host: string;
  port: number;
  user: string;
  auth: Auth;
  legacy: boolean;
  cols: number;
  rows: number;
}

export interface Fingerprint {
  vendor: string;
  os: string;
  mode: string;
  hostname: string | null;
  confidence: number;
}

export type SessionEvent =
  | { type: "fingerprint"; fingerprint: Fingerprint; status: string }
  | { type: "closed"; exitStatus: number | null };

export interface OpenedSession {
  id: SessionId;
  banner: string;
  hostFingerprint: string | null;
}

export function openSession(
  request: ConnectRequest,
  onData: (bytes: Uint8Array) => void,
  onEvent: (event: SessionEvent) => void,
): Promise<OpenedSession> {
  // La salida llega como ArrayBuffer (InvokeResponseBody::Raw): sin JSON ni base64.
  const data = new Channel<ArrayBuffer>();
  data.onmessage = (buf) => onData(new Uint8Array(buf));
  const events = new Channel<SessionEvent>();
  events.onmessage = onEvent;
  return invoke<OpenedSession>("open_session", { request, onData: data, onEvent: events });
}

export const writeSession = (id: SessionId, data: string) =>
  invoke<void>("write_session", { id, data });

export const resizeSession = (id: SessionId, cols: number, rows: number) =>
  invoke<void>("resize_session", { id, cols, rows });

export const closeSession = (id: SessionId) => invoke<void>("close_session", { id });
