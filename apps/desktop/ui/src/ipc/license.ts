// Bindings de la licencia (src-tauri/src/commands/license.rs). Verificación local, sin red.
import { invoke } from "@tauri-apps/api/core";

export type Tier = "free" | "pro" | "enterprise";
export type Feature =
  | "aiExplain" | "multiExec" | "scripting" | "aiCopilot" | "unlimitedTunnels"
  | "vaultSync" | "teamVaults" | "sso" | "sessionAudit" | "policies";
export type LicenseState = "valid" | "expired" | "notCovered";

export interface FeatureInfo {
  feature: Feature;
  minTier: Tier;
  enabled: boolean;
}

export interface LicenseStatus {
  tier: Tier;
  status: LicenseState | null;
  id: string | null;
  licensee: string | null;
  email: string | null;
  licensedTier: Tier | null;
  seats: number | null;
  issued: number | null;
  expires: number | null;
  updatesUntil: number | null;
  features: FeatureInfo[];
  devBuild: boolean;
  buildDate: number;
  loadError: string | null;
}

export const licenseStatus = () => invoke<LicenseStatus>("license_status");
export const licenseActivate = (text: string) => invoke<LicenseStatus>("license_activate", { text });
export const licenseActivateFile = (path: string) => invoke<LicenseStatus>("license_activate_file", { path });
export const licenseRemove = () => invoke<LicenseStatus>("license_remove");

export const allows = (s: LicenseStatus | null, f: Feature) =>
  !!s?.features.find((x) => x.feature === f)?.enabled;

/** Segundos Unix (UTC) → fecha corta en el idioma de la UI. */
export const formatDay = (secs: number, lang: string) =>
  new Date(secs * 1000).toLocaleDateString(lang, { year: "numeric", month: "short", day: "numeric", timeZone: "UTC" });
