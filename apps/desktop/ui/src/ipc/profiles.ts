// Bindings del árbol de sesiones (src-tauri/src/commands/profiles.rs, crate termx-profiles).
import { invoke } from "@tauri-apps/api/core";

export type NodeKind = "folder" | "session";

export type AuthSetting =
  | { kind: "prompt" }
  | { kind: "vault"; credentialId: string }
  | { kind: "keyFile"; path: string; passphraseCredentialId: string | null; certificatePath?: string }
  /** Agente SSH del sistema. Sin `fingerprint`, se prueban todas sus llaves. */
  | { kind: "agent"; socket?: string; fingerprint?: string };

/** Proxy de salida; `none` corta la herencia de la carpeta. */
export interface ProxySetting {
  kind: "none" | "http" | "socks5";
  host: string;
  port: number;
  /** Usuario y contraseña del proxy (credencial de la bóveda). */
  credentialId?: string;
}

export interface DeviceHint {
  vendor: string;
  os: string;
  force: boolean;
}

export type Protocol = "ssh" | "telnet" | "serial";

export type TunnelKind = "local" | "remote" | "dynamic";

/** Túnel guardado (se abre al conectar) o pedido sobre la marcha. */
export interface TunnelSpec {
  kind: TunnelKind;
  /** Vacío = 127.0.0.1. */
  bindAddr: string;
  bindPort: number;
  destHost: string;
  destPort: number;
}

export interface SerialSettings {
  port: string;
  baudRate: number;
  dataBits: number;
  parity: "none" | "odd" | "even";
  stopBits: number;
  flowControl: "none" | "software" | "hardware";
}

export const DEFAULT_SERIAL: SerialSettings = {
  port: "", baudRate: 9600, dataBits: 8, parity: "none", stopBits: 1, flowControl: "none",
};

/** Todo opcional: lo que falta se hereda de la carpeta padre. */
export interface Settings {
  protocol?: Protocol;
  host?: string;
  port?: number;
  username?: string;
  auth?: AuthSetting;
  legacyAlgorithms?: boolean;
  device?: DeviceHint;
  term?: string;
  keepaliveSecs?: number;
  logging?: boolean;
  logDir?: string;
  /** Plantilla del nombre del log (`%n_%Y%m%d-%t.log`). */
  logFileName?: string;
  /** Regex sobre el nombre generado; patrón "" = sin regex (corta la herencia). */
  logNameRewrite?: { pattern: string; replace: string };
  logTimestamps?: boolean;
  logTimestampFormat?: string;
  logRaw?: boolean;
  logNotes?: boolean;
  logLineEnding?: "lf" | "crlf";
  logOnExists?: "unique" | "append" | "overwrite";
  logMaxSizeMb?: number;
  autoReconnect?: boolean;
  color?: string;
  /** Sesión guardada que hace de bastión; "" = conexión directa (corta la herencia). */
  jump?: string;
  proxy?: ProxySetting;
  /** [] = ninguno (corta la herencia). */
  tunnels?: TunnelSpec[];
  serial?: SerialSettings;
}

export interface ProfileNode {
  id: string;
  parent: string | null;
  name: string;
  kind: NodeKind;
  settings: Settings;
  notes: string;
}

export interface Resolved {
  id: string;
  name: string;
  path: string[];
  protocol: Protocol;
  host: string;
  port: number;
  username: string | null;
  auth: AuthSetting;
  legacyAlgorithms: boolean;
  /** null = lo que diga el ajuste global de logs. */
  logging: boolean | null;
  autoReconnect: boolean;
  color: string | null;
  jump: string | null;
  proxy: ProxySetting | null;
  tunnels: TunnelSpec[];
  serial: SerialSettings | null;
}

export interface SearchHit {
  id: string;
  name: string;
  path: string[];
  host: string | null;
  score: number;
}

export const profilesList = () => invoke<ProfileNode[]>("profiles_list");
export const profileAdd = (parent: string | null, kind: NodeKind, name: string, settings: Settings) =>
  invoke<string>("profile_add", { parent, kind, name, settings });
export const profileUpdate = (id: string, name: string, settings: Settings, notes: string) =>
  invoke<void>("profile_update", { id, name, settings, notes });
export const profileMove = (id: string, parent: string | null, index: number | null) =>
  invoke<void>("profile_move", { id, parent, index });
export const profileDelete = (id: string) => invoke<number>("profile_delete", { id });
export const profileDuplicate = (id: string) => invoke<string>("profile_duplicate", { id });
export const profileResolve = (id: string) => invoke<Resolved>("profile_resolve", { id });
export const profilesSearch = (query: string, limit = 20) =>
  invoke<SearchHit[]>("profiles_search", { query, limit });
