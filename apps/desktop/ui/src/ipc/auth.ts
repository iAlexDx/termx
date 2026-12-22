// Preguntas de autenticación y agente SSH (src-tauri/src/commands/auth_prompt.rs).
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface AuthPrompt {
  promptId: number;
  /** `server`: texto del propio servidor. `password`: pide además la contraseña. `pin`: el de la llave física. */
  kind: "server" | "password" | "pin";
  user: string;
  host: string;
  port: number;
  title: string;
  instructions: string;
  fields: { prompt: string; echo: boolean }[];
  /** La respuesta anterior no sirvió. */
  retry: boolean;
}

export const onAuthPrompt = (cb: (p: AuthPrompt) => void) => listen<AuthPrompt>("auth-prompt", (e) => cb(e.payload));
/** Nadie contestó a tiempo: esa pregunta ya no sirve. */
export const onAuthPromptExpired = (cb: (promptId: number) => void) =>
  listen<number>("auth-prompt-expired", (e) => cb(e.payload));
/** Hay que tocar la llave física (`waiting`) o ya no. */
export const onSecurityKeyTouch = (cb: (e: { host: string; waiting: boolean }) => void) =>
  listen<{ host: string; waiting: boolean }>("security-key-touch", (e) => cb(e.payload));

/** `null` = cancelar. */
export const answerAuth = (promptId: number, answers: string[] | null) =>
  invoke<boolean>("answer_auth", { promptId, answers });

export interface AgentKey {
  algorithm: string;
  fingerprint: string;
  comment: string;
  certificate: boolean;
}

export const agentKeys = (socket: string | null) => invoke<AgentKey[]>("agent_keys", { socket });
