// Errores de Rust (CmdError) → texto en el idioma de la UI. Rust manda un código estable;
// para los errores genéricos (SSH, E/S) se añade el detalle técnico original.
import type { CmdError } from "../ipc/error";
import type { MessageKey, Translate } from "./index";

const KNOWN: Record<string, MessageKey> = {
  vaultLocked: "errors.vaultLocked",
  wrongPassword: "errors.wrongPassword",
  vaultExists: "errors.vaultExists",
  vaultMissing: "errors.vaultMissing",
  credentialMissing: "errors.credentialMissing",
  needsPassword: "errors.needsPassword",
  needsUsername: "errors.needsUsername",
  authRejected: "errors.authRejected",
  hostKeyRejected: "errors.hostKeyRejected",
  badKey: "errors.badKey",
  missingHost: "errors.missingHost",
  notFound: "errors.notFound",
  shortMaster: "errors.shortMaster",
  emptyLabel: "errors.emptyLabel",
};

/** Con detalle técnico útil: se muestra traducido + el mensaje original entre paréntesis. */
const WITH_DETAIL = new Set(["hostKeyRejected", "badKey"]);

export function errorText(t: Translate, e: CmdError): string {
  const key = KNOWN[e.code];
  if (!key) return e.message; // ssh, io, invalid…: el detalle técnico tal cual
  return WITH_DETAIL.has(e.code) ? t("errors.detail", { message: t(key), detail: e.message }) : t(key);
}
