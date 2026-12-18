// Bindings de los túneles de una sesión (src-tauri/src/commands/tunnels.rs).
import { invoke } from "@tauri-apps/api/core";
import type { TunnelKind, TunnelSpec } from "./profiles";
import type { SessionId } from "./session";

export interface TunnelInfo {
  id: number;
  kind: TunnelKind;
  bindAddr: string;
  /** Puerto real (si se pidió 0, el asignado). */
  bindPort: number;
  destHost: string;
  destPort: number;
  fromProfile: boolean;
  active: number;
  total: number;
  bytesIn: number;
  bytesOut: number;
}

export const tunnelsList = (id: SessionId) => invoke<TunnelInfo[]>("tunnels_list", { id });
export const tunnelAdd = (id: SessionId, spec: TunnelSpec) => invoke<TunnelInfo[]>("tunnel_add", { id, spec });
export const tunnelRemove = (id: SessionId, tunnel: number) => invoke<TunnelInfo[]>("tunnel_remove", { id, tunnel });

/** `L 127.0.0.1:8080 → 10.0.0.5:80` */
export function tunnelText(t: { kind: TunnelKind; bindAddr: string; bindPort: number; destHost: string; destPort: number }) {
  const bind = `${t.bindAddr || "127.0.0.1"}:${t.bindPort}`;
  if (t.kind === "dynamic") return `D ${bind} (SOCKS5)`;
  return `${t.kind === "local" ? "L" : "R"} ${bind} → ${t.destHost}:${t.destPort}`;
}
