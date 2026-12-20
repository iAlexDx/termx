// Ajuste global de los logs de sesión: se aplica a todas las sesiones salvo lo que cada
// carpeta o sesión cambie en su editor.
import { useEffect, useState } from "react";
import { Modal, btn, btnPrimary } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { DEFAULT_LOG, loggingGet, loggingSet, type LogConfig, type PreviewSample } from "../../ipc/logging";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { LogFields } from "./LogFields";

export const SAMPLE: PreviewSample = {
  session: "rt-core-01",
  host: "10.0.0.1",
  user: "netops",
  port: 22,
  protocol: "ssh",
  folders: ["Clientes", "ACME"],
};

export function LogSettingsPanel({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [cfg, setCfg] = useState<LogConfig | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => { loggingGet().then(setCfg).catch((e) => setError(errorText(t, asCmdError(e)))); }, [t]);

  const save = async () => {
    if (!cfg) return;
    try {
      setCfg(await loggingSet(cfg));
      setError(null);
      setSaved(true);
    } catch (e) {
      setError(errorText(t, asCmdError(e)));
    }
  };

  return (
    <Modal title={t("logs.title")} onClose={onClose} wide>
      <p className="mb-3 text-xs text-ink-500">{t("logs.globalNote")}</p>
      {cfg && <LogFields value={cfg} onChange={(v) => { setCfg(v as LogConfig); setSaved(false); }} sample={SAMPLE} />}
      {error && <p className="mt-3 text-sm text-red-400">{error}</p>}
      <div className="mt-4 flex items-center justify-between gap-2">
        <button type="button" className={btn} onClick={() => { setCfg({ ...DEFAULT_LOG, enabled: cfg?.enabled ?? false }); setSaved(false); }}>
          {t("logs.reset")}
        </button>
        <div className="flex items-center gap-2">
          {saved && <span className="text-xs text-emerald-400" data-testid="log-saved">{t("logs.saved")}</span>}
          <button type="button" className={btn} onClick={onClose}>{t("common.close")}</button>
          <button type="button" className={btnPrimary} data-testid="log-save" onClick={() => void save()}>{t("common.save")}</button>
        </div>
      </div>
    </Modal>
  );
}
