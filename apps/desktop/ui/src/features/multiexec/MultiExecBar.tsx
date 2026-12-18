import { X } from "lucide-react";
// Multi-Exec: el mismo comando a varias sesiones, o el teclado en espejo. Antes de enviar,
// Rust (termx-session::multiexec) avisa de sesiones en modo configuración, fabricantes
// mezclados, sintaxis de otro fabricante y comandos que cambian la configuración o destruyen.
import { useEffect, useMemo, useState, type KeyboardEvent } from "react";
import type { Fingerprint, SessionId } from "../../ipc/session";
import { multiExecCheck, multiExecSend, type Assessment, type Warning } from "../../ipc/multiexec";
import { asCmdError } from "../../ipc/error";
import { VENDOR_NAMES } from "../../app/vendors";
import { useDialogs } from "../dialogs/Dialogs";
import { useT, type Translate } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { VendorBadge } from "../fingerprint/VendorBadge";
import { btnPrimary } from "../../components/ui";

export interface MultiExecSession {
  /** Clave del panel (estable aunque la sesión se reconecte con otro id). */
  key: number;
  sessionId: SessionId;
  name: string;
  fingerprint?: Fingerprint;
  forced?: boolean;
}

interface Props {
  sessions: MultiExecSession[];
  targets: number[];
  onTargets: (keys: number[]) => void;
  mirror: boolean;
  onMirror: (on: boolean) => void;
  onNotice: (text: string) => void;
  onClose: () => void;
  /** La licencia incluye Multi-Exec. Sin ella la barra se ve, pero no envía. */
  allowed: boolean;
  onUpgrade: () => void;
}

export function warningText(t: Translate, w: Warning, nameOf: (id: SessionId) => string): string {
  const list = (ids: SessionId[]) => ids.map(nameOf).join(", ");
  switch (w.code) {
    case "configMode": return t("multiexec.warnings.configMode", { list: list(w.sessions) });
    case "mixedVendors": return t("multiexec.warnings.mixedVendors", { list: w.vendors.map((v) => VENDOR_NAMES[v] ?? v).join(", ") });
    case "syntaxMismatch": return t("multiexec.warnings.syntaxMismatch", { list: list(w.sessions) });
    case "unknownVendor": return t("multiexec.warnings.unknownVendor", { list: list(w.sessions) });
    case "configCommand": return t("multiexec.warnings.configCommand");
    case "destructive": return t("multiexec.warnings.destructive");
  }
}

const severe = (w: Warning) => w.code === "destructive" || w.code === "syntaxMismatch" || w.code === "configMode";

/** Texto del cuadro → bytes para el terminal: cada línea es un comando con Enter. */
const payloadOf = (command: string) =>
  command.replace(/\r\n/g, "\n").replace(/\n+$/, "").split("\n").map((l) => `${l}\r`).join("");

export function MultiExecBar({ sessions, targets, onTargets, mirror, onMirror, onNotice, onClose, allowed, onUpgrade }: Props) {
  const t = useT();
  const dialogs = useDialogs();
  const [command, setCommand] = useState("");
  const [assessment, setAssessment] = useState<Assessment | null>(null);
  const chosen = useMemo(() => sessions.filter((s) => targets.includes(s.key)), [sessions, targets]);
  const ids = chosen.map((s) => s.sessionId);
  const idsKey = ids.join(",");
  const fpKey = chosen.map((s) => `${s.fingerprint?.vendor}/${s.fingerprint?.mode}`).join(",");
  const nameOf = (id: SessionId) => sessions.find((s) => s.sessionId === id)?.name ?? `#${id}`;

  // Se reevalúa al cambiar el comando, los destinos o el fingerprint de alguno.
  useEffect(() => {
    if (!ids.length) { setAssessment(null); return; }
    const timer = window.setTimeout(() => {
      multiExecCheck(ids, mirror ? "" : command).then(setAssessment).catch(() => setAssessment(null));
    }, 120);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [idsKey, fpKey, command, mirror]);

  const toggle = (key: number) =>
    onTargets(targets.includes(key) ? targets.filter((k) => k !== key) : [...targets, key]);

  const send = async () => {
    if (!command.trim()) return;
    if (!ids.length) { onNotice(t("multiexec.noTargets")); return; }
    const a = await multiExecCheck(ids, command).catch(() => null);
    if (a?.confirm) {
      const lines = a.warnings.map((w) => `• ${warningText(t, w, nameOf)}`).join("\n");
      const ok = await dialogs.confirm(
        t("multiexec.confirmTitle", { n: ids.length }),
        `${lines}\n\n${t("multiexec.confirmCommand")}\n${command.trim()}`,
        { danger: a.warnings.some(severe), ok: t("multiexec.sendAnyway") },
      );
      if (!ok) return;
    }
    try {
      const results = await multiExecSend(ids, payloadOf(command));
      const failed = results.filter((r) => r.error);
      onNotice(failed.length
        ? `${t("multiexec.sent", { ok: results.length - failed.length, n: ids.length })} · ${t("multiexec.failed", {
          list: failed.map((r) => `${nameOf(r.id)} (${errorText(t, r.error!)})`).join(", "),
        })}`
        : t("multiexec.sent", { ok: results.length, n: ids.length }));
      setCommand("");
    } catch (e) {
      onNotice(errorText(t, asCmdError(e)));
    }
  };

  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      void send();
    }
  };

  const warnings = assessment?.warnings ?? [];
  return (
    <div className="border-t border-ink-800/80 bg-ink-900 px-3 py-2 text-xs" data-testid="multiexec-bar" aria-label={t("multiexec.title")}>
      {!allowed && (
        <div className="mb-1.5 flex items-center gap-2 rounded-md border border-brand-500/30 bg-brand-500/5 px-2 py-1" data-testid="needs-pro">
          <span className="text-ink-200">{t("license.needsPro", { feature: t("license.feature.multiExec") })}</span>
          <button className="ml-auto text-brand-300 hover:underline" onClick={onUpgrade}>{t("license.seePlans")}</button>
        </div>
      )}
      <div className="mb-1 flex flex-wrap items-center gap-1">
        <span className="mr-1 font-semibold text-brand-300">{t("multiexec.title")}</span>
        <span className="text-ink-500">{t("multiexec.targets")}:</span>
        {sessions.length === 0 && <span className="text-ink-500">{t("multiexec.noSessions")}</span>}
        {sessions.map((s) => (
          <label key={s.key} data-testid={`mx-target-${s.name}`}
            className={`flex cursor-pointer items-center gap-1 rounded-md border px-1.5 py-0.5 ${targets.includes(s.key) ? "border-brand-600 bg-brand-950/40" : "border-ink-700"}`}>
            <input type="checkbox" checked={targets.includes(s.key)} onChange={() => toggle(s.key)} />
            <span className="max-w-40 truncate">{s.name}</span>
            <VendorBadge fp={s.fingerprint} forced={s.forced} />
          </label>
        ))}
        <button className="px-1 text-ink-400 hover:text-ink-100" onClick={() => onTargets(sessions.map((s) => s.key))}>{t("multiexec.all")}</button>
        <button className="px-1 text-ink-400 hover:text-ink-100" onClick={() => onTargets([])}>{t("multiexec.none")}</button>
        <span className="flex-1" />
        <label className="flex items-center gap-1 text-ink-300" title={t("multiexec.mirrorTip")}>
          <input type="checkbox" checked={mirror} disabled={!allowed} onChange={(e) => onMirror(e.target.checked)} data-testid="mx-mirror" />
          {t("multiexec.mirror")}
        </label>
        <button onClick={onClose} aria-label={t("multiexec.close")} className="ml-2 grid h-6 w-6 place-items-center rounded-md text-ink-500 transition-colors hover:bg-ink-800 hover:text-ink-100"><X size={15} aria-hidden /></button>
      </div>
      {!mirror ? (
        <div className="flex items-start gap-2">
          <textarea rows={Math.min(4, Math.max(1, command.split("\n").length))} value={command}
            onChange={(e) => setCommand(e.target.value)} onKeyDown={onKey} spellCheck={false}
            placeholder={t("multiexec.placeholder", { n: ids.length })} data-testid="mx-command"
            className="min-w-0 flex-1 resize-none rounded-md border border-ink-700 bg-ink-950 px-2 py-1 font-mono text-xs outline-none focus:border-brand-500" />
          <button className={`${btnPrimary} py-1 text-xs`} disabled={!allowed || !command.trim() || !ids.length} onClick={() => void send()}>
            {t("multiexec.send")}
          </button>
        </div>
      ) : (
        <p className="rounded-md bg-amber-500/10 px-2 py-1 text-amber-300">{t("multiexec.mirrorOn", { n: ids.length })}</p>
      )}
      {warnings.length > 0 && (
        <ul className="mt-1 space-y-0.5" data-testid="mx-warnings">
          {warnings.map((w, i) => (
            <li key={i} className={severe(w) ? "text-red-400" : "text-amber-300"}>⚠ {warningText(t, w, nameOf)}</li>
          ))}
        </ul>
      )}
    </div>
  );
}
