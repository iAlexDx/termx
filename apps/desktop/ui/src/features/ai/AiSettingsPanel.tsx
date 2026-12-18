// Ajustes → IA local. Chunk diferido: solo se descarga si el usuario abre este panel
// o deja la IA encendida. Apagada, ningún código de este directorio llega a ejecutarse.
import { useState } from "react";
import { Label, Modal, btn, btnDanger, btnPrimary, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  DEFAULT_URLS, aiDetect, aiDisable, aiEnable, type AiSettings, type AiStatus, type ProviderInfo,
  type ProviderKind,
} from "../../ipc/ai";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";

const PROVIDERS: ProviderKind[] = ["ollama", "lm_studio", "llama_cpp"];

const DEFAULTS: AiSettings = {
  enabled: false, provider: "ollama", baseUrl: DEFAULT_URLS.ollama, model: null, contextLines: 40,
};

interface Props {
  status: AiStatus;
  onStatus: (s: AiStatus) => void;
  onClose: () => void;
}

export default function AiSettingsPanel({ status, onStatus, onClose }: Props) {
  const t = useT();
  const [form, setForm] = useState<AiSettings>(status.settings ?? DEFAULTS);
  const [detected, setDetected] = useState<ProviderInfo[] | null>(null);
  const [busy, setBusy] = useState<"detect" | "enable" | "disable" | null>(null);
  const [error, setError] = useState<string | null>(status.error ? errorText(t, status.error) : null);

  const set = (patch: Partial<AiSettings>) => setForm((f) => ({ ...f, ...patch }));
  const pickProvider = (provider: ProviderKind) => {
    // Al cambiar de proveedor, la URL por defecto del nuevo (si no se había tocado).
    const untouched = Object.values(DEFAULT_URLS).includes(form.baseUrl);
    set({ provider, baseUrl: untouched ? DEFAULT_URLS[provider] : form.baseUrl, model: null });
  };

  const models = detected?.find((d) => d.kind === form.provider)?.models
    ?? (status.settings?.provider === form.provider ? status.models : []);

  const detect = async () => {
    setBusy("detect"); setError(null);
    try {
      const found = await aiDetect();
      setDetected(found);
      // Si el proveedor elegido no está pero hay otro, se propone el primero encontrado.
      if (found.length && !found.some((f) => f.kind === form.provider)) {
        set({ provider: found[0].kind, baseUrl: found[0].base_url.replace(/\/$/, ""), model: null });
      }
    } finally { setBusy(null); }
  };

  const enable = async () => {
    setBusy("enable"); setError(null);
    try { onStatus(await aiEnable({ ...form, enabled: true })); }
    catch (e) { setError(errorText(t, asCmdError(e))); }
    finally { setBusy(null); }
  };

  const disable = async () => {
    setBusy("disable"); setError(null);
    try { onStatus(await aiDisable()); }
    catch (e) { setError(errorText(t, asCmdError(e))); }
    finally { setBusy(null); }
  };

  if (!status.available) {
    return (
      <Modal title={t("ai.settingsTitle")} onClose={onClose}>
        <p className="text-sm text-neutral-400">{t("ai.notBuilt")}</p>
      </Modal>
    );
  }

  return (
    <Modal title={t("ai.settingsTitle")} onClose={onClose} wide>
      <div className="space-y-4 text-sm" data-testid="ai-settings">
        <div className={`flex items-center justify-between rounded border px-3 py-2 ${status.enabled ? "border-emerald-700 bg-emerald-950/30" : "border-neutral-700"}`}>
          <div>
            <div className="font-medium" data-testid="ai-state">
              {status.enabled ? t("ai.stateOn", { model: status.model ?? "?" }) : t("ai.stateOff")}
            </div>
            <div className="text-xs text-neutral-400">{status.enabled ? t("ai.onHint") : t("ai.offHint")}</div>
          </div>
          {status.enabled
            ? <button className={btnDanger} disabled={busy !== null} onClick={disable} data-testid="ai-disable">{busy === "disable" ? "…" : t("ai.disable")}</button>
            : <button className={btnPrimary} disabled={busy !== null} onClick={enable} data-testid="ai-enable">{busy === "enable" ? t("ai.enabling") : t("ai.enable")}</button>}
        </div>

        <ul className="list-disc space-y-0.5 pl-5 text-xs text-neutral-400">
          <li>{t("ai.privacyLocal")}</li>
          <li>{t("ai.privacyInsert")}</li>
          <li>{t("ai.privacySanitize")}</li>
          <li>{t("ai.privacyOff")}</li>
        </ul>

        <div className="flex items-center gap-2">
          <button className={btn} disabled={busy !== null} onClick={detect} data-testid="ai-detect">
            {busy === "detect" ? t("ai.detecting") : t("ai.detect")}
          </button>
          <span className="text-xs text-neutral-500">{t("ai.detectHint")}</span>
        </div>
        {detected && (
          detected.length === 0
            ? <p className="text-xs text-amber-300" data-testid="ai-detected-none">{t("ai.detectedNone")}</p>
            : <ul className="space-y-1" data-testid="ai-detected">
                {detected.map((d) => (
                  <li key={d.kind}>
                    <button onClick={() => set({ provider: d.kind, baseUrl: d.base_url.replace(/\/$/, ""), model: null })}
                      className={`flex w-full items-center justify-between rounded border px-2 py-1 text-left hover:border-sky-600 ${form.provider === d.kind ? "border-sky-600" : "border-neutral-700"}`}>
                      <span>✓ {t(`ai.providers.${d.kind}`)} <span className="text-neutral-500">{d.base_url}</span></span>
                      <span className="text-xs text-neutral-400">{t("ai.modelCount", { n: d.models.length })}</span>
                    </button>
                  </li>
                ))}
              </ul>
        )}

        <div className="grid grid-cols-2 gap-3">
          <Label text={t("ai.provider")}>
            <select className={input} value={form.provider} onChange={(e) => pickProvider(e.target.value as ProviderKind)} data-testid="ai-provider">
              {PROVIDERS.map((p) => <option key={p} value={p}>{t(`ai.providers.${p}`)}</option>)}
            </select>
          </Label>
          <Label text={t("ai.url")} hint={t("ai.urlHint")}>
            <input className={input} value={form.baseUrl} onChange={(e) => set({ baseUrl: e.target.value })} data-testid="ai-url" />
          </Label>
          <Label text={t("ai.model")} hint={t("ai.modelHint")}>
            {models.length ? (
              <select className={input} value={form.model ?? ""} onChange={(e) => set({ model: e.target.value || null })} data-testid="ai-model">
                <option value="">{t("ai.modelAuto")}</option>
                {models.map((m) => <option key={m} value={m}>{m}</option>)}
              </select>
            ) : (
              <input className={input} value={form.model ?? ""} placeholder={t("ai.modelAuto")}
                onChange={(e) => set({ model: e.target.value || null })} data-testid="ai-model" />
            )}
          </Label>
          <Label text={t("ai.contextLines")} hint={t("ai.contextHint")}>
            <input className={input} type="number" min={5} max={200} value={form.contextLines}
              onChange={(e) => set({ contextLines: Math.max(5, Math.min(200, Number(e.target.value) || 40)) })} />
          </Label>
        </div>

        {error && <p className="text-sm text-red-400" data-testid="ai-error">{error}</p>}

        <div className="flex justify-end gap-2">
          {status.enabled && (
            <button className={btnPrimary} disabled={busy !== null} onClick={enable} data-testid="ai-apply">
              {busy === "enable" ? t("ai.enabling") : t("ai.apply")}
            </button>
          )}
          <button className={btn} onClick={onClose}>{t("common.close")}</button>
        </div>
      </div>
    </Modal>
  );
}
