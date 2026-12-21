// Licencia y actualizaciones. La licencia se verifica en local (Ed25519): pegar el texto o
// abrir el archivo .lic. Sin licencia, o caducada, TermX sigue funcionando en Free.
import { useEffect, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { BadgeCheck, Download, KeyRound, RefreshCw, RotateCw } from "lucide-react";
import { Modal, btn, btnDanger, btnPrimary, formatBytes, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { edition } from "../../ipc/edition";
import {
  formatDay, licenseActivate, licenseActivateFile, licenseRemove, type LicenseStatus, type Tier,
} from "../../ipc/license";
import {
  appRelaunch, coveredBy, updateCheck, updateInstall, updateSetAuto, updateStatus, type UpdateInfo, type UpdateStatus,
} from "../../ipc/updates";
import { useDialogs } from "../dialogs/Dialogs";
import { useI18n } from "../../i18n";
import { errorText } from "../../i18n/errors";

export const TIER_STYLE: Record<Tier, string> = {
  free: "bg-ink-800 text-ink-300",
  pro: "bg-brand-500/20 text-brand-300",
  enterprise: "bg-amber-500/20 text-amber-300",
};

interface Props {
  status: LicenseStatus;
  onStatus: (s: LicenseStatus) => void;
  /** Actualización ya encontrada al arrancar (si la hubo). */
  update: UpdateInfo | null;
  onUpdate: (u: UpdateInfo | null) => void;
  onClose: () => void;
}

export function LicensePanel({ status, onStatus, update, onUpdate, onClose }: Props) {
  const { t, lang } = useI18n();
  const dialogs = useDialogs();
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);
  const [upd, setUpd] = useState<UpdateStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [upToDate, setUpToDate] = useState(false);
  const [progress, setProgress] = useState<{ downloaded: number; total: number | null } | null>(null);
  const [installed, setInstalled] = useState(false);

  useEffect(() => { updateStatus().then(setUpd).catch(() => {}); }, []);

  const fail = (e: unknown) => setError(errorText(t, asCmdError(e)));
  const done = (s: LicenseStatus) => { onStatus(s); setText(""); setError(null); setInfo(t("license.activated")); };

  const activate = async () => {
    setInfo(null);
    try { done(await licenseActivate(text)); } catch (e) { fail(e); }
  };
  const fromFile = async () => {
    setInfo(null);
    const w = window as unknown as { __termxNextPath?: string };
    let path: string | null = null;
    if ((import.meta.env.DEV || import.meta.env.VITE_TERMX_E2E) && w.__termxNextPath) {
      path = w.__termxNextPath; delete w.__termxNextPath;
    } else {
      const r = await openDialog({ multiple: false, directory: false, filters: [{ name: "TermX", extensions: ["lic", "txt", "key"] }] });
      path = typeof r === "string" ? r : null;
    }
    if (!path) return;
    try { done(await licenseActivateFile(path)); } catch (e) { fail(e); }
  };
  const remove = async () => {
    if (!await dialogs.confirm(t("license.removeTitle"), t("license.removeConfirm"), { danger: true })) return;
    try { onStatus(await licenseRemove()); setInfo(null); } catch (e) { fail(e); }
  };

  const check = async () => {
    setChecking(true); setError(null); setUpToDate(false);
    try {
      const u = await updateCheck();
      onUpdate(u);
      setUpToDate(u === null);
    } catch (e) { fail(e); } finally { setChecking(false); }
  };
  const install = async () => {
    if (update && !covered
      && !await dialogs.confirm(t("updates.notCoveredTitle"), t("updates.notCoveredBody", { version: update.version }))) return;
    setError(null);
    setProgress({ downloaded: 0, total: null });
    try {
      await updateInstall((e) => {
        if (e.type === "progress") setProgress({ downloaded: e.downloaded, total: e.total });
      });
      setInstalled(true);
    } catch (e) { fail(e); setProgress(null); }
  };
  const toggleAuto = async (on: boolean) => {
    try { await updateSetAuto(on); setUpd((u) => u && { ...u, checkOnStart: on }); } catch (e) { fail(e); }
  };

  const covered = !update || coveredBy(status.updatesUntil, update.date);
  const day = (s: number | null) => (s ? formatDay(s, lang) : null);
  const stateText = status.status === "expired" ? t("license.stateExpired")
    : status.status === "notCovered" ? t("license.stateNotCovered", { date: day(status.updatesUntil) ?? "" })
    : null;

  return (
    <Modal title={t("license.title")} onClose={onClose} wide>
      <div className="space-y-5 text-sm" data-testid="license-panel">
        {error && <p className="text-red-400">{error}</p>}
        {info && <p className="text-emerald-400">{info}</p>}

        <section className="space-y-3">
          <div className="flex items-center gap-3">
            <span className={`rounded-md px-2.5 py-1 text-xs font-semibold uppercase tracking-wide ${TIER_STYLE[status.tier]}`}
              data-testid="license-tier">{t(`license.tier.${status.tier}`)}</span>
            <span className="text-ink-300">
              {status.licensee ? t("license.licensedTo", { name: status.licensee }) : t("license.noLicense")}
            </span>
            {status.devBuild && <span className="ml-auto rounded bg-amber-500/15 px-2 py-0.5 text-xs text-amber-300">{t("license.devBuild")}</span>}
          </div>
          {stateText && <p className="rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-amber-200">{stateText}</p>}
          {status.loadError && <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-red-300">{t("license.loadError", { detail: status.loadError })}</p>}
          {status.id && (
            <dl className="grid grid-cols-[9rem_1fr] gap-x-4 gap-y-1 text-[13px]">
              <dt className="text-ink-500">{t("license.id")}</dt><dd className="font-mono text-ink-300">{status.id}</dd>
              {status.email && <><dt className="text-ink-500">{t("license.email")}</dt><dd className="text-ink-300">{status.email}</dd></>}
              <dt className="text-ink-500">{t("license.seats")}</dt><dd className="text-ink-300">{status.seats}</dd>
              <dt className="text-ink-500">{t("license.issued")}</dt><dd className="text-ink-300">{day(status.issued)}</dd>
              <dt className="text-ink-500">{t("license.expires")}</dt><dd className="text-ink-300">{day(status.expires) ?? t("license.never")}</dd>
              <dt className="text-ink-500">{t("license.updatesUntil")}</dt><dd className="text-ink-300">{day(status.updatesUntil) ?? t("license.allVersions")}</dd>
            </dl>
          )}
          <ul className="grid grid-cols-2 gap-1.5">
            {status.features.map((f) => (
              <li key={f.feature} data-testid={`feature-${f.feature}`}
                className={`flex items-center gap-2 rounded-md border px-2.5 py-1.5 ${f.enabled ? "border-emerald-500/25 bg-emerald-500/5 text-ink-200" : "border-ink-800 text-ink-500"}`}>
                <BadgeCheck size={14} aria-hidden className={f.enabled ? "text-emerald-400" : "text-ink-600"} />
                <span className="flex-1">{t(`license.feature.${f.feature}`)}</span>
                <span className={`rounded px-1.5 text-[10px] font-semibold uppercase ${TIER_STYLE[f.minTier]}`}>{t(`license.tier.${f.minTier}`)}</span>
              </li>
            ))}
          </ul>
          <p className="text-xs text-ink-500">{t(edition()?.edition === "lite" ? "license.liteIncludes" : "license.freeIncludes")}</p>
        </section>

        <section className="space-y-2 border-t border-ink-800 pt-4">
          <h3 className="flex items-center gap-2 font-medium text-ink-200"><KeyRound size={15} aria-hidden />{t("license.activateTitle")}</h3>
          <textarea className={`${input} h-20 font-mono text-xs`} placeholder="TERMX1.…" value={text}
            aria-label={t("license.paste")} onChange={(e) => setText(e.target.value)} spellCheck={false} />
          <div className="flex flex-wrap gap-2">
            <button className={btnPrimary} disabled={!text.trim()} onClick={activate}>{t("license.activate")}</button>
            <button className={btn} onClick={fromFile}>{t("license.fromFile")}</button>
            {status.id && <button className={`${btnDanger} ml-auto`} onClick={remove}>{t("license.remove")}</button>}
          </div>
          <p className="text-xs text-ink-500">{t("license.offline")}</p>
        </section>

        <section className="space-y-2 border-t border-ink-800 pt-4" data-testid="updates">
          <h3 className="flex items-center gap-2 font-medium text-ink-200"><RefreshCw size={15} aria-hidden />{t("updates.title")}</h3>
          <p className="text-ink-400">{t("updates.current", { version: upd?.currentVersion ?? "…" })}
            {status.buildDate > 0 && ` · ${formatDay(status.buildDate, lang)}`}</p>
          {upd && !upd.configured && <p className="text-ink-500">{t(upd.notInEdition ? "updates.notInEdition" : "updates.notConfigured")}</p>}
          {upd?.configured && (
            <>
              <label className="flex items-center gap-2 text-ink-300">
                <input type="checkbox" checked={upd.checkOnStart} onChange={(e) => void toggleAuto(e.target.checked)} />
                {t("updates.auto")}
              </label>
              {!update && (
                <button className={btn} onClick={check} disabled={checking}>
                  <RotateCw size={14} aria-hidden className={checking ? "animate-spin" : ""} />{t("updates.check")}
                </button>
              )}
              {upToDate && !update && <p className="text-emerald-400">{t("updates.upToDate")}</p>}
              {update && (
                <div className="space-y-2 rounded-md border border-brand-500/30 bg-brand-500/5 p-3" data-testid="update-available">
                  <p className="font-medium text-ink-100">
                    {t("updates.available", { version: update.version })}
                    {update.date && <span className="font-normal text-ink-400"> · {formatDay(update.date, lang)}</span>}
                  </p>
                  {update.notes && <p className="whitespace-pre-line text-ink-300">{update.notes}</p>}
                  {!covered && <p className="text-amber-300">{t("updates.notCoveredShort", { date: day(status.updatesUntil) ?? "" })}</p>}
                  {installed ? (
                    <button className={btnPrimary} onClick={() => void appRelaunch()}>{t("updates.restart")}</button>
                  ) : progress ? (
                    <p className="text-ink-300">{t("updates.downloading", {
                      done: formatBytes(progress.downloaded), total: progress.total ? formatBytes(progress.total) : "?" })}</p>
                  ) : (
                    <button className={btnPrimary} onClick={install}><Download size={14} aria-hidden />{t("updates.install")}</button>
                  )}
                </div>
              )}
              <p className="text-xs text-ink-500">{t("updates.signed")}</p>
            </>
          )}
        </section>
      </div>
    </Modal>
  );
}
