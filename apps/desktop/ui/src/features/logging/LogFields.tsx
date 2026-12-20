// Campos del log de sesión, compartidos por el ajuste global y el editor de perfiles.
// En el editor cada campo vacío hereda (de la carpeta o del ajuste global) y se dice de dónde.
import { useEffect, useState } from "react";
import { Label, field, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  NAME_TOKENS, loggingPreview,
  type LogConfig, type LogPreview, type PreviewSample,
} from "../../ipc/logging";
import { useT, type MessageKey } from "../../i18n";
import { errorText } from "../../i18n/errors";

export interface LogInherit {
  /** Valores efectivos si la sesión no fija nada. */
  values: LogConfig;
  /** Carpeta de la que viene cada campo; si falta, viene del ajuste global. */
  from: Partial<Record<keyof LogConfig, string>>;
}

interface Props {
  value: Partial<LogConfig>;
  onChange: (v: Partial<LogConfig>) => void;
  /** Solo en el editor de perfiles. Sin esto, los campos son el ajuste global. */
  inherit?: LogInherit;
  sample: PreviewSample;
}

type RegexMode = "" | "own" | "none";

/** Ajuste efectivo: lo heredado con lo propio encima. */
export function mergeLog(inherit: LogConfig, own: Partial<LogConfig>): LogConfig {
  const out = { ...inherit };
  for (const [k, v] of Object.entries(own)) if (v !== undefined) (out as Record<string, unknown>)[k] = v;
  return out;
}

export function LogFields({ value, onChange, inherit, sample }: Props) {
  const t = useT();
  const eff = inherit ? mergeLog(inherit.values, value) : (value as LogConfig);
  const set = <K extends keyof LogConfig>(k: K, v: LogConfig[K] | undefined) => onChange({ ...value, [k]: v });
  const yesNo = (b: boolean) => (b ? t("common.yes") : t("common.no")).toLowerCase();
  const fromText = (k: keyof LogConfig) => inherit?.from[k] ?? t("logs.global");
  const inheritText = (k: keyof LogConfig, shown: string) =>
    t("logs.inheritFrom", { value: shown, from: fromText(k) });

  const boolSelect = (k: "enabled" | "timestamps" | "notes" | "raw", labels?: [string, string]) => {
    const [on, off] = labels ?? [t("common.yes"), t("common.no")];
    const v = value[k];
    return (
      <select className={`${field} w-full`} data-testid={`log-${k}`} value={v === undefined ? "" : v ? "yes" : "no"}
        onChange={(e) => set(k, e.target.value === "" ? undefined : e.target.value === "yes")}>
        {inherit && <option value="">{inheritText(k, labels ? (inherit.values[k] ? on : off).toLowerCase() : yesNo(inherit.values[k]))}</option>}
        <option value="yes">{on}</option>
        <option value="no">{off}</option>
      </select>
    );
  };

  const enumSelect = <K extends "lineEnding" | "onExists">(k: K, options: LogConfig[K][]) => (
    <select className={`${field} w-full`} data-testid={`log-${k}`} value={value[k] ?? ""}
      onChange={(e) => set(k, (e.target.value || undefined) as LogConfig[K] | undefined)}>
      {inherit && <option value="">{inheritText(k, t(`logs.${k}.${inherit.values[k]}` as MessageKey).toLowerCase())}</option>}
      {options.map((o) => <option key={o} value={o}>{t(`logs.${k}.${o}` as MessageKey)}</option>)}
    </select>
  );

  const text = (k: "dir" | "fileName" | "timestampFormat", fallback: string, testid: string) => (
    <input className={`${input} font-mono`} data-testid={testid} value={value[k] ?? ""}
      onChange={(e) => set(k, inherit && e.target.value === "" ? undefined : e.target.value)}
      placeholder={inherit ? inheritText(k, inherit.values[k] || fallback) : fallback} />
  );

  const regexMode: RegexMode = value.nameRegex === undefined ? "" : value.nameRegex === "" ? "none" : "own";
  const [regexOpen, setRegexOpen] = useState<RegexMode>(regexMode);
  const showRegexInputs = !inherit || regexOpen === "own";

  // Vista previa del nombre con los datos de ejemplo (Rust arma el nombre real).
  const [preview, setPreview] = useState<LogPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const key = JSON.stringify([eff, sample]);
  useEffect(() => {
    const id = setTimeout(() => {
      loggingPreview(eff, sample)
        .then((p) => { setPreview(p); setPreviewError(null); })
        .catch((e) => { setPreview(null); setPreviewError(errorText(t, asCmdError(e))); });
    }, 150);
    return () => clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, t]);

  const insertToken = (tok: string) => set("fileName", (value.fileName ?? (inherit ? eff.fileName : "")) + tok);

  return (
    <div className="space-y-3" data-testid="log-fields">
      <div className="grid grid-cols-3 gap-3">
        <Label text={t(inherit ? "logs.enabledSession" : "logs.enabledGlobal")}>{boolSelect("enabled")}</Label>
        <div className="col-span-2">
          <Label text={t("logs.dir")}>{text("dir", t("logs.dirDefault"), "log-dir")}</Label>
        </div>
      </div>

      <Label text={t("logs.fileName")} hint={t("logs.fileNameHint")}>
        {text("fileName", eff.fileName, "log-fileName")}
      </Label>
      <div className="flex flex-wrap gap-1" aria-label={t("logs.tokens")}>
        {NAME_TOKENS.map((tok) => (
          <button key={tok} type="button" onClick={() => insertToken(tok)}
            title={t(`logs.token.${tok.slice(1)}` as MessageKey)}
            className="rounded bg-ink-800 px-1.5 py-0.5 font-mono text-[11px] text-ink-300 ring-1 ring-inset ring-white/5 hover:bg-ink-700 hover:text-ink-100">
            {tok} <span className="font-sans text-ink-500">{t(`logs.token.${tok.slice(1)}` as MessageKey)}</span>
          </button>
        ))}
      </div>

      <div className="grid grid-cols-3 gap-3">
        {inherit && (
          <Label text={t("logs.regex")}>
            <select className={`${field} w-full`} data-testid="log-regexMode" value={regexOpen} onChange={(e) => {
              const m = e.target.value as RegexMode;
              setRegexOpen(m);
              if (m === "") onChange({ ...value, nameRegex: undefined, nameReplace: undefined });
              if (m === "none") onChange({ ...value, nameRegex: "", nameReplace: "" });
              if (m === "own") onChange({ ...value, nameRegex: value.nameRegex || inherit.values.nameRegex || "", nameReplace: value.nameReplace ?? inherit.values.nameReplace });
            }}>
              <option value="">{inheritText("nameRegex", inherit.values.nameRegex ? `/${inherit.values.nameRegex}/` : t("logs.regexNone").toLowerCase())}</option>
              <option value="own">{t("logs.regexOwn")}</option>
              <option value="none">{t("logs.regexNone")}</option>
            </select>
          </Label>
        )}
        {showRegexInputs && (
          <>
            <Label text={t("logs.regexPattern")}>
              <input className={`${input} font-mono`} data-testid="log-nameRegex" value={value.nameRegex ?? ""}
                placeholder={"\\.corp\\.example\\.com$"} onChange={(e) => set("nameRegex", e.target.value)} />
            </Label>
            <Label text={t("logs.regexReplace")}>
              <input className={`${input} font-mono`} data-testid="log-nameReplace" value={value.nameReplace ?? ""}
                placeholder={t("logs.regexReplaceHint")} onChange={(e) => set("nameReplace", e.target.value)} />
            </Label>
          </>
        )}
      </div>
      {!inherit && <p className="-mt-1 text-xs text-ink-500">{t("logs.regexHelp")}</p>}

      <div className="rounded-md border border-ink-800 bg-ink-950/50 px-3 py-2 text-xs" data-testid="log-preview">
        <div className="mb-0.5 text-ink-500">{t("logs.preview", { session: sample.session })}</div>
        {previewError ? <div className="text-red-400">{previewError}</div> : preview && (
          <>
            <div className="break-all font-mono text-ink-200" data-testid="log-preview-path">{preview.path}</div>
            <div className="mt-1 font-mono text-ink-400" data-testid="log-preview-stamp">
              <span className="font-sans text-ink-500">{t("logs.previewLine")} </span>{preview.stamp}Router# show clock
            </div>
            {eff.enabled === false && <div className="mt-0.5 text-ink-500">{t("logs.previewOff")}</div>}
          </>
        )}
      </div>

      <div className="grid grid-cols-3 gap-3">
        <Label text={t("logs.output")}>{boolSelect("raw", [t("logs.raw"), t("logs.plain")])}</Label>
        <Label text={t("logs.timestamps")}>{boolSelect("timestamps")}</Label>
        <Label text={t("logs.timestampFormat")} hint={t("logs.stampHint")}>
          {text("timestampFormat", "[%Y-%m-%d %h:%M:%s.%l] ", "log-timestampFormat")}
        </Label>
        <Label text={t("logs.notes")}>{boolSelect("notes")}</Label>
        <Label text={t("logs.lineEnding.label")}>{enumSelect("lineEnding", ["lf", "crlf"])}</Label>
        <Label text={t("logs.onExists.label")}>{enumSelect("onExists", ["unique", "append", "overwrite"])}</Label>
        <Label text={t("logs.maxSize")} hint={t("logs.maxSizeHint")}>
          <input className={input} type="number" min={0} data-testid="log-maxSizeMb" value={value.maxSizeMb ?? ""}
            onChange={(e) => set("maxSizeMb", e.target.value === "" ? (inherit ? undefined : 0) : Math.max(0, Number(e.target.value)))}
            placeholder={inherit ? inheritText("maxSizeMb", String(inherit.values.maxSizeMb)) : "0"} />
        </Label>
      </div>
    </div>
  );
}
