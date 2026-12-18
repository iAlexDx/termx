// Bindings del árbol de sesiones (src-tauri/src/commands/profiles.rs, crate termx-profiles).
import { invoke } from "@tauri-apps/api/core";

export type NodeKind = "folder" | "session";

export type AuthSetting =
  | { kind: "prompt" }
  | { kind: "vault"; credentialId: string }
  | { kind: "keyFile"; path: string; passphraseCredentialId: string | null };

export interface DeviceHint {
  vendor: string;
  os: string;
  force: boolean;
}

/** Todo opcional: lo que falta se hereda de la carpeta padre. */
export interface Settings {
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
  autoReconnect?: boolean;
  color?: string;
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
  host: string;
  port: number;
  username: string | null;
  auth: AuthSetting;
  legacyAlgorithms: boolean;
  logging: boolean;
  autoReconnect: boolean;
  color: string | null;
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
