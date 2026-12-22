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
  missingSerialPort: "errors.missingSerialPort",
  jumpMissing: "errors.jumpMissing",
  jumpCycle: "errors.jumpCycle",
  jumpNotSsh: "errors.jumpNotSsh",
  jumpTooDeep: "errors.jumpTooDeep",
  jumpNeedsCredential: "errors.jumpNeedsCredential",
  invalidTunnel: "errors.invalidTunnel",
  tunnel: "errors.tunnel",
  notSsh: "errors.notSsh",
  exists: "errors.exists",
  sftpNotFound: "errors.sftpNotFound",
  permissionDenied: "errors.permissionDenied",
  cancelled: "errors.cancelled",
  sftpUnavailable: "errors.sftpUnavailable",
  telnet: "errors.telnet",
  serial: "errors.serial",
  patternEmpty: "errors.patternEmpty",
  patternMatchesEmpty: "errors.patternMatchesEmpty",
  patternInvalid: "errors.patternInvalid",
  aiDisabled: "errors.aiDisabled",
  aiNonLocal: "errors.aiNonLocal",
  aiBadUrl: "errors.aiBadUrl",
  aiUnavailable: "errors.aiUnavailable",
  aiBadResponse: "errors.aiBadResponse",
  aiNoModels: "errors.aiNoModels",
  aiNotBuilt: "errors.aiNotBuilt",
  aiNoEngine: "errors.aiNoEngine",
  aiNoModel: "errors.aiNoModel",
  aiEngineFailed: "errors.aiEngineFailed",
  aiEngineTimeout: "errors.aiEngineTimeout",
  aiDownloadCancelled: "errors.aiDownloadCancelled",
  aiDownloadCorrupt: "errors.aiDownloadCorrupt",
  aiDownloadNetwork: "errors.aiDownloadNetwork",
  aiDisk: "errors.aiDisk",
  aiNotGguf: "errors.aiNotGguf",
  needsLicense: "errors.needsLicense",
  licenseSignature: "errors.licenseSignature",
  licenseMalformed: "errors.licenseMalformed",
  licenseUnsupported: "errors.licenseUnsupported",
  scriptName: "errors.scriptName",
  scriptTooBig: "errors.scriptTooBig",
  updaterNotConfigured: "errors.updaterNotConfigured",
  notInEdition: "errors.notInEdition",
  updater: "errors.updater",
  notAnExport: "errors.notAnExport",
  logBadRegex: "errors.logBadRegex",
  logEmptyName: "errors.logEmptyName",
  logUnavailable: "errors.logUnavailable",
  logFailed: "errors.logFailed",
  localIo: "errors.localIo",
  importRead: "errors.importRead",
  importNoSheet: "errors.importNoSheet",
  authCancelled: "access.errCancelled",
  moreAuth: "access.errMore",
  agentUnavailable: "access.errAgent",
  agentEmpty: "access.errAgentEmpty",
  agentTooManyKeys: "access.errAgentMany",
  badCertificate: "access.errCert",
  certificateExpired: "access.errCertExpired",
  skNoDevice: "access.errSkNone",
  skWrongDevice: "access.errSkWrong",
  skTimeout: "access.errSkTimeout",
  skPin: "access.errSkPin",
  skPinBlocked: "access.errSkBlocked",
  securityKey: "access.errSk",
  proxy: "access.errProxy",
  proxyAuth: "access.errProxyAuth",
  invalidProxy: "access.errProxyInvalid",
};

/** Con detalle técnico útil: se muestra traducido + el mensaje original entre paréntesis. */
const WITH_DETAIL = new Set([
  "logBadRegex", "hostKeyRejected", "badKey", "invalidTunnel", "tunnel", "exists", "sftpNotFound", "permissionDenied",
  "telnet", "serial", "jumpNotSsh", "jumpCycle", "patternInvalid", "aiBadUrl", "aiUnavailable", "aiBadResponse",
  "aiEngineFailed", "aiEngineTimeout", "aiDownloadNetwork", "aiDisk",
  "moreAuth", "agentUnavailable", "badCertificate", "securityKey", "proxy",
  "updater", "logFailed", "localIo", "importRead",
]);

export function errorText(t: Translate, e: CmdError): string {
  const key = KNOWN[e.code];
  // ssh, io, invalid…: el detalle técnico tal cual.
  const text = !key ? e.message
    : WITH_DETAIL.has(e.code) ? t("errors.detail", { message: t(key), detail: e.message })
    : t(key);
  // Fallos en un bastión: se dice en cuál (el destino ni se llegó a tocar).
  return e.hop && e.code !== "jumpNeedsCredential" ? t("errors.viaHop", { hop: e.hop, message: text }) : text;
}
