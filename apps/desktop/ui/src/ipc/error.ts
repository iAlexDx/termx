// Error de los comandos (src-tauri/src/commands/error.rs): código estable + mensaje.
export interface CmdError {
  code: string;
  message: string;
  /** Bastión en el que falló la conexión (ProxyJump). */
  hop?: string;
  /** Tope alcanzado (errores limit*). */
  limit?: number;
}

export function asCmdError(err: unknown): CmdError {
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    return err as CmdError;
  }
  return { code: "unknown", message: String(err) };
}
