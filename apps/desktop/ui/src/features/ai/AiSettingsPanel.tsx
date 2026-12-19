// Ajustes → IA local. Chunk diferido: solo se descarga si el usuario abre este panel
// o deja la IA encendida. Apagada, ningún código de este directorio llega a ejecutarse.
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Label, Modal, btn, btnDanger, btnPrimary, formatBytes, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  DEFAULT_URLS, aiDetect, aiDisable, aiEnable, aiEngine, aiModelCancel, aiModelDelete, aiModelDownload,
  aiModelImport, type AiSettings, type AiStatus, type DownloadProgress, type EngineInfo, type ProviderInfo,
  type ProviderKind,
} from "../../ipc/ai";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";

const PROVIDERS: ProviderKind[] = ["builtin", "ollama", "lm_studio", "llama_cpp"];

const DEFAULTS: AiSettings = {
  enabled: false, provider: "builtin", baseUrl: DEFAULT_URLS.ollama, model: null, contextLines: 40,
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

  const [engine, setEngine] = useState<EngineInfo | null>(null);
  // «Descargar y encender»: al terminar la descarga de este modelo se enciende sola.
  const [enableAfter, setEnableAfter] = useState<string | null>(null);

  const set = (patch: Partial<AiSettings>) => setForm((f) => ({ ...f, ...patch }));
  const pickProvider = (provider: ProviderKind) => {
    // Al cambiar de proveedor, la URL por defecto del nuevo (si no se había tocado).
    const untouched = Object.values(DEFAULT_URLS).includes(form.baseUrl) || form.provider === "builtin";
    const baseUrl = provider === "builtin" ? form.baseUrl : untouched ? DEFAULT_URLS[provider] : form.baseUrl;
    set({ provider, baseUrl, model: null });
  };

  // Motor integrado: qué trae esta instalación y el progreso de las descargas.
  useEffect(() => {
    let alive = true;
    aiEngine().then((info) => {
      if (!alive) return;
      setEngine(info);
      // Sin motor incluido y sin ajustes guardados: se propone Ollama como antes.
      if (info && !info.bundled && !status.settings) set({ provider: "ollama", baseUrl: DEFAULT_URLS.ollama });
    }).catch(() => {});
    const un = listen<DownloadProgress>("ai-download", (e) => {
      const p = e.payload;
      setEngine((cur) => cur && { ...cur, download: p });
      if (p.state !== "running") aiEngine().then((info) => alive && setEngine(info)).catch(() => {});
      if (p.state === "error" && p.error) setError(errorText(t, p.error));
    });
    return () => { alive = false; un.then((f) => f()); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const builtin = form.provider === "builtin";
  const installed = engine?.installed ?? [];
  const downloading = engine?.download?.state === "running" ? engine.download : null;
  const recommended = engine?.catalog.find((m) => m.recommended) ?? engine?.catalog[0];
  const needsModel = builtin && engine?.bundled && installed.length === 0;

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

  const enable = async (settings: AiSettings = form) => {
    setBusy("enable"); setError(null);
    try { onStatus(await aiEnable({ ...settings, enabled: true })); }
    catch (e) { setError(errorText(t, asCmdError(e))); }
    finally { setBusy(null); }
  };

  const download = async (id: string, thenEnable = false) => {
    setError(null);
    try {
      await aiModelDownload(id);
      setEngine((cur) => cur && { ...cur, download: { id, done: 0, total: cur.catalog.find((m) => m.id === id)?.size ?? 0, state: "running", error: null } });
      if (thenEnable) setEnableAfter(id);
    } catch (e) { setError(errorText(t, asCmdError(e))); }
  };

  // Al terminar la descarga pedida con «Descargar y encender», se elige ese modelo y se enciende.
  useEffect(() => {
    const d = engine?.download;
    if (!enableAfter || !d || d.id !== enableAfter || d.state === "running") return;
    setEnableAfter(null);
    if (d.state === "done") {
      const file = engine?.catalog.find((m) => m.id === d.id)?.file ?? null;
      const next = { ...form, model: file };
      setForm(next);
      void enable(next);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine?.download, enableAfter]);

  const removeModel = async (file: string) => {
    if (!window.confirm(t("ai.builtin.confirmDelete", { file }))) return;
    try {
      setEngine(await aiModelDelete(file));
      if (form.model === file) set({ model: null });
    } catch (e) { setError(errorText(t, asCmdError(e))); }
  };

  const importModel = async () => {
    const w = window as unknown as { __termxNextPath?: string };
    let path: string | null = null;
    if ((import.meta.env.DEV || import.meta.env.VITE_TERMX_E2E) && w.__termxNextPath) {
      path = w.__termxNextPath; delete w.__termxNextPath;
    } else {
      const r = await openDialog({ multiple: false, directory: false, filters: [{ name: "GGUF", extensions: ["gguf"] }] });
      path = typeof r === "string" ? r : null;
    }
    if (!path) return;
    setError(null);
    try { setEngine(await aiModelImport(path)); } catch (e) { setError(errorText(t, asCmdError(e))); }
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
        <p className="text-sm text-ink-400">{t("ai.notBuilt")}</p>
      </Modal>
    );
  }

  return (
    <Modal title={t("ai.settingsTitle")} onClose={onClose} wide>
      <div className="space-y-4 text-sm" data-testid="ai-settings">
        <div className={`flex items-center justify-between rounded-md border px-3 py-2 ${status.enabled ? "border-emerald-700 bg-emerald-950/30" : "border-ink-700"}`}>
          <div>
            <div className="font-medium" data-testid="ai-state">
              {status.enabled ? t("ai.stateOn", { model: status.model ?? "?" }) : t("ai.stateOff")}
            </div>
            <div className="text-xs text-ink-400">{status.enabled ? t("ai.onHint") : t("ai.offHint")}</div>
          </div>
          {status.enabled
            ? <button className={btnDanger} disabled={busy !== null} onClick={disable} data-testid="ai-disable">{busy === "disable" ? "…" : t("ai.disable")}</button>
            : needsModel && recommended
              ? <button className={btnPrimary} disabled={busy !== null || !!downloading} onClick={() => download(recommended.id, true)} data-testid="ai-enable">
                  {downloading
                    ? t("ai.builtin.downloadingShort", { pct: downloading.total ? Math.floor((downloading.done / downloading.total) * 100) : 0 })
                    : t("ai.builtin.downloadAndEnable", { size: formatBytes(recommended.size) })}
                </button>
              : <button className={btnPrimary} disabled={busy !== null} onClick={() => enable()} data-testid="ai-enable">{busy === "enable" ? t("ai.enabling") : t("ai.enable")}</button>}
        </div>

        <ul className="list-disc space-y-0.5 pl-5 text-xs text-ink-400">
          <li>{t("ai.privacyLocal")}</li>
          <li>{t("ai.privacyInsert")}</li>
          <li>{t("ai.privacySanitize")}</li>
          <li>{t("ai.privacyOff")}</li>
        </ul>

        <Label text={t("ai.provider")}>
          <select className={input} value={form.provider} onChange={(e) => pickProvider(e.target.value as ProviderKind)} data-testid="ai-provider">
            {PROVIDERS.map((p) => <option key={p} value={p}>{t(`ai.providers.${p}`)}</option>)}
          </select>
        </Label>

        {builtin ? (
          <div className="space-y-3 rounded-md border border-ink-700 p-3" data-testid="ai-builtin">
            {engine && !engine.bundled ? (
              <p className="text-xs text-amber-300" data-testid="ai-no-engine">{t("ai.builtin.notBundled")}</p>
            ) : (
              <>
                <p className="text-xs text-ink-400">{t("ai.builtin.intro")}</p>
                <ul className="space-y-1.5" data-testid="ai-catalog">
                  {engine?.catalog.map((m) => {
                    const d = downloading?.id === m.id ? downloading : null;
                    const pct = d && d.total ? Math.floor((d.done / d.total) * 100) : 0;
                    return (
                      <li key={m.id} className={`rounded-md border px-2 py-1.5 ${form.model === m.file ? "border-brand-600" : "border-ink-700"}`} data-testid={`ai-model-${m.id}`}>
                        <div className="flex items-center justify-between gap-2">
                          <label className="flex min-w-0 items-center gap-2">
                            <input type="radio" name="ai-builtin-model" disabled={!m.installed}
                              checked={m.installed && (form.model === m.file || (!form.model && m.recommended))}
                              onChange={() => set({ model: m.file })} />
                            <span className="truncate">
                              {t("ai.builtin.model", { name: m.name, size: formatBytes(m.size), license: m.license, ram: m.ramGb })}
                              {m.recommended && <span className="ml-1 rounded bg-brand-900/60 px-1 text-[10px] uppercase text-brand-200">{t("ai.builtin.recommended")}</span>}
                            </span>
                          </label>
                          {m.installed
                            ? <span className="flex items-center gap-2 text-xs">
                                <span className="text-emerald-400">✓ {t("ai.builtin.installed")}</span>
                                <button className="text-ink-400 hover:text-red-400" onClick={() => removeModel(m.file)}>{t("ai.builtin.delete")}</button>
                              </span>
                            : d
                              ? <button className={btn} onClick={() => aiModelCancel()} data-testid="ai-download-cancel">{t("ai.builtin.cancel")}</button>
                              : <button className={btn} disabled={!!downloading} onClick={() => download(m.id)} data-testid="ai-download">{t("ai.builtin.download")}</button>}
                        </div>
                        {d && (
                          <div className="mt-1.5" data-testid="ai-download-progress">
                            <div className="h-1.5 overflow-hidden rounded bg-ink-800">
                              <div className="h-full bg-brand-500 transition-[width]" style={{ width: `${pct}%` }} />
                            </div>
                            <div className="mt-0.5 text-[11px] text-ink-400">
                              {t("ai.builtin.downloading", { done: formatBytes(d.done), total: formatBytes(d.total), pct })}
                            </div>
                          </div>
                        )}
                      </li>
                    );
                  })}
                  {installed.filter((f) => !engine?.catalog.some((m) => m.file === f.file)).map((f) => (
                    <li key={f.file} className={`flex items-center justify-between rounded-md border px-2 py-1.5 ${form.model === f.file ? "border-brand-600" : "border-ink-700"}`}>
                      <label className="flex min-w-0 items-center gap-2">
                        <input type="radio" name="ai-builtin-model" checked={form.model === f.file} onChange={() => set({ model: f.file })} />
                        <span className="truncate">{f.file} <span className="text-ink-500">· {formatBytes(f.size)} · {t("ai.builtin.other")}</span></span>
                      </label>
                      <button className="text-xs text-ink-400 hover:text-red-400" onClick={() => removeModel(f.file)}>{t("ai.builtin.delete")}</button>
                    </li>
                  ))}
                </ul>
                {needsModel && !downloading && <p className="text-xs text-amber-300">{t("ai.builtin.noModel")}</p>}
                <div className="flex items-center gap-2">
                  <button className={btn} onClick={importModel} data-testid="ai-import">{t("ai.builtin.import")}</button>
                  <span className="text-xs text-ink-500">{t("ai.builtin.importHint")}</span>
                </div>
                <p className="text-xs text-ink-500">{t("ai.builtin.privacy")}</p>
                {engine && <p className="truncate text-[11px] text-ink-600" title={engine.modelsDir}>{t("ai.builtin.folder", { dir: engine.modelsDir })}</p>}
              </>
            )}
          </div>
        ) : (
          <>
            <div className="flex items-center gap-2">
              <button className={btn} disabled={busy !== null} onClick={detect} data-testid="ai-detect">
                {busy === "detect" ? t("ai.detecting") : t("ai.detect")}
              </button>
              <span className="text-xs text-ink-500">{t("ai.detectHint")}</span>
            </div>
            {detected && (
              detected.length === 0
                ? <p className="text-xs text-amber-300" data-testid="ai-detected-none">{t("ai.detectedNone")}</p>
                : <ul className="space-y-1" data-testid="ai-detected">
                    {detected.map((d) => (
                      <li key={d.kind}>
                        <button onClick={() => set({ provider: d.kind, baseUrl: d.base_url.replace(/\/$/, ""), model: null })}
                          className={`flex w-full items-center justify-between rounded-md border px-2 py-1 text-left hover:border-brand-600 ${form.provider === d.kind ? "border-brand-600" : "border-ink-700"}`}>
                          <span>✓ {t(`ai.providers.${d.kind}`)} <span className="text-ink-500">{d.base_url}</span></span>
                          <span className="text-xs text-ink-400">{t("ai.modelCount", { n: d.models.length })}</span>
                        </button>
                      </li>
                    ))}
                  </ul>
            )}
            <div className="grid grid-cols-2 gap-3">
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
            </div>
          </>
        )}

        <Label text={t("ai.contextLines")} hint={t("ai.contextHint")}>
          <input className={input} type="number" min={5} max={200} value={form.contextLines}
            onChange={(e) => set({ contextLines: Math.max(5, Math.min(200, Number(e.target.value) || 40)) })} />
        </Label>

        {error && <p className="text-sm text-red-400" data-testid="ai-error">{error}</p>}

        <div className="flex justify-end gap-2">
          {status.enabled && (
            <button className={btnPrimary} disabled={busy !== null} onClick={() => enable()} data-testid="ai-apply">
              {busy === "enable" ? t("ai.enabling") : t("ai.apply")}
            </button>
          )}
          <button className={btn} onClick={onClose}>{t("common.close")}</button>
        </div>
      </div>
    </Modal>
  );
}
