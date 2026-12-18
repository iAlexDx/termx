import { useEffect, useState } from "react";
import { Modal, btn, btnDanger, btnPrimary } from "../../components/ui";
import { useT } from "../../i18n";
import { answerHostKey, onHostKeyPrompt, type HostKeyDecision, type HostKeyPrompt } from "../../ipc/hostKey";

/** Pregunta TOFU: host nuevo o llave cambiada. Varias preguntas se muestran en cola. */
export function HostKeyDialog() {
  const t = useT();
  const [queue, setQueue] = useState<HostKeyPrompt[]>([]);

  useEffect(() => {
    const un = onHostKeyPrompt((p) => setQueue((q) => [...q, p]));
    return () => { void un.then((f) => f()); };
  }, []);

  const current = queue[0];
  if (!current) return null;
  const changed = current.previousFingerprint !== null;
  const target = current.port === 22 ? current.host : `${current.host}:${current.port}`;

  // Varios paneles abriendo el mismo host a la vez (split, reconexión) = una sola pregunta.
  const same = (p: HostKeyPrompt) =>
    p.host === current.host && p.port === current.port && p.fingerprint === current.fingerprint;
  const answer = (d: HostKeyDecision) => {
    for (const p of queue.filter(same)) void answerHostKey(p.promptId, d);
    setQueue((q) => q.filter((p) => !same(p)));
  };

  return (
    <Modal title={changed ? t("hostKey.changedTitle") : t("hostKey.unknownTitle")} onClose={() => answer("reject")}>
      <div className="space-y-3 text-sm">
        {changed ? (
          <p className="rounded border border-red-700 bg-red-950/60 p-2 text-red-200">
            {t("hostKey.changedBody", { target })}
          </p>
        ) : (
          <p className="text-neutral-300">{t("hostKey.unknownBody", { target })}</p>
        )}
        <dl className="space-y-1 font-mono text-xs">
          <div><dt className="inline text-neutral-500">{t("hostKey.type")}: </dt><dd className="inline">{current.algorithm}</dd></div>
          <div><dt className="inline text-neutral-500">{t("hostKey.fingerprint")}: </dt><dd className="inline break-all text-neutral-100">{current.fingerprint}</dd></div>
          {changed && (
            <div><dt className="inline text-neutral-500">{t("hostKey.saved")}: </dt><dd className="inline break-all text-neutral-400">{current.previousFingerprint}</dd></div>
          )}
        </dl>
        <div className="flex justify-end gap-2 pt-1">
          <button className={btn} onClick={() => answer("reject")} autoFocus={changed}>{t("common.cancel")}</button>
          <button className={btn} onClick={() => answer("acceptOnce")}>{t("hostKey.once")}</button>
          <button className={changed ? btnDanger : btnPrimary} onClick={() => answer("acceptAndSave")} autoFocus={!changed}>
            {changed ? t("hostKey.replace") : t("hostKey.trust")}
          </button>
        </div>
      </div>
    </Modal>
  );
}
