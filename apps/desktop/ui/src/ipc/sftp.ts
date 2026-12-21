// Bindings del panel SFTP (src-tauri/src/commands/sftp.rs, crate termx-sftp).
import { Channel, invoke } from "@tauri-apps/api/core";
import type { CmdError } from "./error";
import type { SessionId } from "./session";

export type EntryKind = "dir" | "file" | "link" | "other";

export interface Entry {
  name: string;
  kind: EntryKind;
  size: number;
  modified: number | null;
  permissions: number | null;
}

export interface Listing {
  path: string;
  entries: Entry[];
}

export interface Progress {
  current: string;
  done: number;
  total: number;
  filesDone: number;
  filesTotal: number;
}

export type TransferEvent =
  | ({ type: "progress"; transferId: number } & Progress)
  | { type: "done"; transferId: number; path: string }
  | { type: "failed"; transferId: number; error: CmdError };

export const sftpHome = (id: SessionId) => invoke<string>("sftp_home", { id });
export const sftpList = (id: SessionId, path: string) => invoke<Listing>("sftp_list", { id, path });
export const sftpMkdir = (id: SessionId, path: string) => invoke<void>("sftp_mkdir", { id, path });
export const sftpRename = (id: SessionId, from: string, to: string) => invoke<void>("sftp_rename", { id, from, to });
export const sftpRemove = (id: SessionId, path: string) => invoke<number>("sftp_remove", { id, path });
export const defaultDownloadDir = () => invoke<string>("default_download_dir");
export const transferCancel = (transferId: number) => invoke<void>("transfer_cancel", { transferId });

function channel(onEvent: (e: TransferEvent) => void) {
  const c = new Channel<TransferEvent>();
  c.onmessage = onEvent;
  return c;
}

/** Devuelve el id de la transferencia; el avance llega por `onEvent`. */
export const sftpDownload = (id: SessionId, remote: string, localDir: string, onEvent: (e: TransferEvent) => void) =>
  invoke<number>("sftp_download", { id, remote, localDir, onProgress: channel(onEvent) });

export const sftpUpload = (id: SessionId, paths: string[], remoteDir: string, onEvent: (e: TransferEvent) => void) =>
  invoke<number>("sftp_upload", { id, paths, remoteDir, onProgress: channel(onEvent) });

/** Ruta remota POSIX. */
export const joinRemote = (dir: string, name: string) => (dir.endsWith("/") ? `${dir}${name}` : `${dir}/${name}`);
export function parentRemote(path: string) {
  const p = path.replace(/\/+$/, "");
  const i = p.lastIndexOf("/");
  return i <= 0 ? "/" : p.slice(0, i);
}

/** Panel local de Transferencias: carpeta de inicio y contenido de una carpeta del equipo. */
export const localHome = () => invoke<string>("local_home");
export const localList = (path: string) => invoke<Listing>("local_list", { path });
