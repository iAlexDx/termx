// Bindings de Multi-Exec (src-tauri/src/commands/multiexec.rs).
import { invoke } from "@tauri-apps/api/core";
import type { CmdError } from "./error";
import type { SessionId } from "./session";

export type Warning =
  | { code: "configMode"; sessions: SessionId[] }
  | { code: "mixedVendors"; vendors: string[] }
  | { code: "syntaxMismatch"; sessions: SessionId[] }
  | { code: "unknownVendor"; sessions: SessionId[] }
  | { code: "configCommand" }
  | { code: "destructive" };

export interface Assessment {
  risk: "low" | "config" | "destructive";
  warnings: Warning[];
  /** Pedir confirmación antes de enviar. */
  confirm: boolean;
}

/** `command` vacío = teclado espejo (solo se valoran los destinos). */
export const multiExecCheck = (ids: SessionId[], command: string) =>
  invoke<Assessment>("multi_exec_check", { ids, command });

export const multiExecSend = (ids: SessionId[], data: string) =>
  invoke<{ id: SessionId; error: CmdError | null }[]>("multi_exec_send", { ids, data });
