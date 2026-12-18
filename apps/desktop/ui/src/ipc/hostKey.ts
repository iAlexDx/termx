// Diálogo de llave de host y known_hosts (src-tauri/src/commands/{host_key,known_hosts}.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface HostKeyPrompt {
  promptId: number;
  host: string;
  port: number;
  algorithm: string;
  fingerprint: string;
  /** Presente si había otra llave guardada para ese host: posible ataque. */
  previousFingerprint: string | null;
}

export type HostKeyDecision = "reject" | "acceptOnce" | "acceptAndSave";

export const onHostKeyPrompt = (cb: (p: HostKeyPrompt) => void) =>
  listen<HostKeyPrompt>("host-key-prompt", (e) => cb(e.payload));

export const answerHostKey = (promptId: number, decision: HostKeyDecision) =>
  invoke<boolean>("answer_host_key", { promptId, decision });

export interface KnownHost {
  line: number;
  hosts: string;
  algorithm: string;
  fingerprint: string;
}

export const knownHostsList = () => invoke<KnownHost[]>("known_hosts_list");
export const knownHostsRemove = (line: number) => invoke<boolean>("known_hosts_remove", { line });
