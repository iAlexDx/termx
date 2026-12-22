// Bindings de la bóveda (src-tauri/src/commands/vault.rs). Nunca devuelven secretos.
import { invoke } from "@tauri-apps/api/core";

export interface VaultStatus {
  exists: boolean;
  unlocked: boolean;
  path: string;
}

export interface CredentialMeta {
  id: string;
  label: string;
  username: string | null;
  note: string | null;
  kind: "password" | "private_key";
  /** La llave tiene un certificado OpenSSH guardado. */
  certificate: boolean;
  createdAt: number;
  updatedAt: number;
}

export type NewSecret =
  | { kind: "password"; password: string }
  | { kind: "privateKey"; pem?: string; path?: string; passphrase?: string; certificate?: string }
  | { kind: "generateEd25519" };

export interface SavedCredential {
  id: string;
  publicKey: string | null;
}

export const vaultStatus = () => invoke<VaultStatus>("vault_status");
export const vaultCreate = (master: string) => invoke<void>("vault_create", { master });
export const vaultUnlock = (master: string) => invoke<void>("vault_unlock", { master });
export const vaultLock = () => invoke<void>("vault_lock");
export const vaultList = () => invoke<CredentialMeta[]>("vault_list");
export const vaultAdd = (label: string, username: string | null, secret: NewSecret) =>
  invoke<SavedCredential>("vault_add", { credential: { label, username, secret } });
export const vaultRename = (id: string, label: string, username: string | null) =>
  invoke<void>("vault_rename", { id, label, username });
export const vaultDelete = (id: string) => invoke<void>("vault_delete", { id });
export const vaultPublicKey = (id: string) => invoke<string>("vault_public_key", { id });
/** `null` = quitar el certificado. */
export const vaultSetCertificate = (id: string, certificate: string | null) =>
  invoke<void>("vault_set_certificate", { id, certificate });
export const vaultChangeMaster = (current: string, next: string) =>
  invoke<void>("vault_change_master", { current, new: next });

export interface ExportHeader {
  exportedAt: number;
  count: number;
}

export interface ImportReport {
  added: number;
  updated: number;
  unchanged: number;
}

/** Devuelve cuántas credenciales se exportaron. */
export const vaultExport = (path: string, passphrase: string) => invoke<number>("vault_export", { path, passphrase });
export const vaultImportInspect = (path: string) => invoke<ExportHeader>("vault_import_inspect", { path });
export const vaultImport = (path: string, passphrase: string) => invoke<ImportReport>("vault_import", { path, passphrase });
