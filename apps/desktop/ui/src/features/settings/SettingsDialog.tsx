// Ventana de Ajustes (engrane abajo en la barra de actividades): reúne todo lo configurable.
// Los paneles que ya existían (logs, pestaña nueva, resaltado, bóveda, IA, licencia) se
// muestran aquí como una sección más (ver `Embedded` en components/ui).
import { Suspense, lazy, useEffect, useMemo, useState, type ReactNode } from "react";
import {
  Bot, FileText, Globe, Highlighter, KeyRound, Keyboard, Palette, Plug, Plus, Search, Settings2, SquareTerminal, Ticket, X,
} from "lucide-react";
import { Embedded, btn, btnPrimary, field } from "../../components/ui";
import { LANGUAGES, useI18n, type Lang, type MessageKey } from "../../i18n";
import { useTheme } from "../theme/ThemeProvider";
import { THEMES, THEME_IDS } from "../theme/themes";
import { LogSettingsPanel } from "../logging/LogSettingsPanel";
import { NewTabSettings } from "../newtab/NewTabSettings";
import { HighlightPanel } from "../highlight/HighlightPanel";
import { VaultPanel } from "../vault/VaultPanel";
import { LicensePanel } from "../license/LicensePanel";
import type { AiStatus } from "../../ipc/ai";
import type { LicenseStatus } from "../../ipc/license";
import { updateSetAuto, updateStatus, type UpdateInfo, type UpdateStatus } from "../../ipc/updates";
import { hasCap } from "../../ipc/edition";
import { CURSOR_STYLES, FONT_SIZE, PASTE_LINES, SCROLLBACK, UI_DEFAULTS, useUiSettings, type UiSettings } from "./uiSettings";
import { commandHistory } from "../completion/history";
import { noSftp } from "../completion/controller";
import { SHORTCUT_LIST } from "../../app/shortcuts";

const AiSettingsPanel = lazy(() => import("../ai/AiSettingsPanel"));

export const SECTION_IDS = [
  "general", "appearance", "terminal", "connection", "logs", "newtab", "keyboard", "highlight", "vault", "ai", "license",
] as const;
export type SectionId = (typeof SECTION_IDS)[number];

const ICONS: Record<SectionId, typeof Globe> = {
  general: Settings2, appearance: Palette, terminal: SquareTerminal, connection: Plug, logs: FileText, newtab: Plus,
  keyboard: Keyboard, highlight: Highlighter, vault: KeyRound, ai: Bot, license: Ticket,
};

interface Props {
  initial?: SectionId;
  onClose: () => void;
  onVaultChanged: () => void;
  /** Ajustes › Bóveda: abrir "Importar sesiones" (Excel/CSV). */
  onImportSessions?: () => void;
  ai: AiStatus | null;
  onAiStatus: (s: AiStatus) => void;
  license: LicenseStatus | null;
  onLicense: (s: LicenseStatus) => void;
  update: UpdateInfo | null;
  onUpdate: (u: UpdateInfo | null) => void;
}

export function SettingsDialog({ initial = "general", onClose, onVaultChanged, onImportSessions, ai, onAiStatus, license, onLicense, update, onUpdate }: Props) {
  const { t, lang, setLang } = useI18n();
  const [section, setSection] = useState<SectionId>(initial);
  const [query, setQuery] = useState("");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Un diálogo abierto encima (confirmación, editor de regla) cierra primero el suyo.
      if (e.key === "Escape" && !document.querySelector("[role=dialog][aria-label]:not([data-settings])")) {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const available = SECTION_IDS.filter((s) =>
    (s !== "ai" || (ai?.available ?? false)) && (s !== "license" || license !== null) && (s !== "ai" || hasCap("ai")));
  // El buscador mira el nombre de la sección y las palabras de sus ajustes.
  const q = query.trim().toLowerCase();
  const visible = available.filter((s) => !q || `${t(`settings.section.${s}`)} ${t(`settings.keywords.${s}`)}`.toLowerCase().includes(q));
  const current = visible.includes(section) ? section : visible[0] ?? section;

  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-ink-950/70 p-6 backdrop-blur-sm"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div role="dialog" aria-label={t("settings.title")} data-settings data-testid="settings"
        className="flex h-[min(46rem,92vh)] w-[min(64rem,96vw)] flex-col overflow-hidden rounded-xl border border-ink-700/70 bg-ink-900 shadow-2xl shadow-black/60">
        <header className="flex h-12 shrink-0 items-center justify-between border-b border-ink-800 px-5">
          <h2 className="text-[15px] font-semibold tracking-tight text-ink-50">{t("settings.title")}</h2>
          <button onClick={onClose} aria-label={t("common.close")}
            className="-mr-1.5 grid h-7 w-7 place-items-center rounded-md text-ink-500 transition-colors hover:bg-ink-800 hover:text-ink-100">
            <X size={16} aria-hidden />
          </button>
        </header>
        <div className="flex min-h-0 flex-1">
          <nav aria-label={t("settings.sections")} className="flex w-56 shrink-0 flex-col gap-0.5 overflow-auto border-r border-ink-800 p-2.5">
            <label className="mb-2 flex items-center gap-2 rounded-md border border-ink-700/70 bg-ink-950/50 px-2.5 py-1.5 text-xs text-ink-400 focus-within:border-brand-500">
              <Search size={13} aria-hidden />
              <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("settings.search")}
                aria-label={t("settings.search")} data-testid="settings-search"
                className="min-w-0 flex-1 bg-transparent text-ink-100 outline-none placeholder:text-ink-500" />
            </label>
            {visible.map((s) => {
              const Icon = ICONS[s];
              const on = s === current;
              return (
                <button key={s} onClick={() => setSection(s)} aria-current={on ? "page" : undefined} data-section={s}
                  className={`flex items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-[13px] transition-colors ${on ? "bg-ink-800 font-semibold text-ink-50" : "text-ink-300 hover:bg-ink-800/70 hover:text-ink-100"}`}>
                  <Icon size={15} aria-hidden className={on ? "text-brand-300" : "text-ink-500"} />
                  {t(`settings.section.${s}`)}
                </button>
              );
            })}
            {visible.length === 0 && <p className="px-2.5 py-2 text-xs text-ink-500">{t("settings.noMatch")}</p>}
          </nav>
          <div className="min-w-0 flex-1 overflow-auto px-7 py-5" data-testid={`settings-${current}`}>
            <h3 className="text-base font-semibold text-ink-50">{t(`settings.section.${current}`)}</h3>
            <p className="mb-5 mt-0.5 text-xs text-ink-500">{t(`settings.desc.${current}`)}</p>
            <Embedded>
              {current === "general" && <GeneralSection lang={lang} setLang={setLang} />}
              {current === "appearance" && <AppearanceSection />}
              {current === "terminal" && <TerminalSection />}
              {current === "connection" && <ConnectionSection />}
              {current === "logs" && <LogSettingsPanel onClose={onClose} />}
              {current === "newtab" && <NewTabSettings onClose={onClose} />}
              {current === "keyboard" && <KeyboardSection />}
              {current === "highlight" && <HighlightPanel onClose={onClose} />}
              {current === "vault" && (
                <>
                  {onImportSessions && (
                    <Row label={t("import.button")} hint={t("import.settingsHint")}>
                      <button className={btn} onClick={onImportSessions} data-testid="settings-import">{t("import.pick")}</button>
                    </Row>
                  )}
                  <VaultPanel onClose={onClose} onChanged={onVaultChanged} />
                </>
              )}
              {current === "ai" && ai && (
                <Suspense fallback={null}><AiSettingsPanel status={ai} onStatus={onAiStatus} onClose={onClose} /></Suspense>
              )}
              {current === "license" && license && (
                <LicensePanel status={license} onStatus={onLicense} update={update} onUpdate={onUpdate} onClose={onClose} />
              )}
            </Embedded>
          </div>
        </div>
        <footer className="flex h-12 shrink-0 items-center justify-between border-t border-ink-800 px-5 text-xs text-ink-500">
          <span>{t("settings.instant")}</span>
          <button className={btnPrimary} onClick={onClose} data-testid="settings-done">{t("settings.done")}</button>
        </footer>
      </div>
    </div>
  );
}

// ---------- Piezas comunes ----------

function Heading({ children }: { children: ReactNode }) {
  return <div className="mb-1 mt-5 text-[11px] font-semibold uppercase tracking-wider text-ink-500 first:mt-0">{children}</div>;
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 border-b border-ink-800/70 py-2.5 last:border-0">
      <div className="min-w-0">
        <div className="text-[13px] text-ink-100">{label}</div>
        {hint && <div className="mt-0.5 text-xs text-ink-500">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

export function Switch({ on, onChange, label, testId }: { on: boolean; onChange: (v: boolean) => void; label: string; testId?: string }) {
  return (
    <button type="button" role="switch" aria-checked={on} aria-label={label} data-testid={testId} onClick={() => onChange(!on)}
      className={`flex h-5 w-9 items-center rounded-full p-0.5 transition-colors ${on ? "justify-end bg-brand-500" : "justify-start bg-ink-700"}`}>
      <span className="h-4 w-4 rounded-full bg-white shadow" />
    </button>
  );
}

function Segmented<T extends string>({ value, options, onChange, label }: {
  value: T; options: { value: T; label: string }[]; onChange: (v: T) => void; label: string;
}) {
  return (
    <div role="radiogroup" aria-label={label} className="flex rounded-md bg-ink-950/60 p-0.5 ring-1 ring-inset ring-ink-700">
      {options.map((o) => (
        <button key={o.value} type="button" role="radio" aria-checked={o.value === value} onClick={() => onChange(o.value)}
          className={`rounded px-2.5 py-1 text-xs transition-colors ${o.value === value ? "bg-brand-600 text-white" : "text-ink-300 hover:text-ink-100"}`}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

function ResetButton({ keys }: { keys: (keyof UiSettings)[] }) {
  const t = useI18n().t;
  const [, set] = useUiSettings();
  return (
    <div className="mt-5">
      <button className={btn} onClick={() => set(Object.fromEntries(keys.map((k) => [k, UI_DEFAULTS[k]])) as Partial<UiSettings>)}>
        {t("settings.resetSection")}
      </button>
    </div>
  );
}

// ---------- Secciones ----------

function GeneralSection({ lang, setLang }: { lang: Lang; setLang: (l: Lang) => void }) {
  const t = useI18n().t;
  const [upd, setUpd] = useState<UpdateStatus | null>(null);
  useEffect(() => { updateStatus().then(setUpd).catch(() => {}); }, []);
  return (
    <div>
      <Row label={t("app.language")} hint={t("settings.languageHint")}>
        <select className={`${field} w-48`} value={lang} data-testid="settings-language"
          onChange={(e) => setLang(e.target.value as Lang)} aria-label={t("app.language")}>
          {(Object.keys(LANGUAGES) as Lang[]).map((l) => <option key={l} value={l}>{LANGUAGES[l]}</option>)}
        </select>
      </Row>
      {upd?.configured && !upd.notInEdition && (
        <Row label={t("settings.checkUpdates")} hint={t("settings.version", { version: upd.currentVersion })}>
          <Switch on={upd.checkOnStart} label={t("settings.checkUpdates")}
            onChange={(v) => { void updateSetAuto(v).then(() => setUpd({ ...upd, checkOnStart: v })); }} />
        </Row>
      )}
    </div>
  );
}

function AppearanceSection() {
  const t = useI18n().t;
  const { theme, setTheme } = useTheme();
  const [ui, set] = useUiSettings();
  return (
    <div>
      <Heading>{t("theme.title")}</Heading>
      <div role="radiogroup" aria-label={t("theme.title")} data-testid="theme-cards" className="grid grid-cols-3 gap-2.5 py-2">
        {THEME_IDS.map((id) => {
          const d = THEMES[id];
          const on = theme === id;
          return (
            <button key={id} role="radio" aria-checked={on} data-theme-id={id} onClick={() => setTheme(id)}
              className={`overflow-hidden rounded-lg text-left transition ${on ? "ring-2 ring-brand-500" : "ring-1 ring-ink-700 hover:ring-ink-500"}`}>
              <div className="flex h-14" style={{ background: d.ink[10] }}>
                <div className="w-1/4" style={{ background: d.ink[9] }} />
                <div className="flex flex-1 flex-col justify-center gap-1 px-2">
                  <span className="h-1.5 w-3/4 rounded-full" style={{ background: d.terminal.green as string }} />
                  <span className="h-1.5 w-1/2 rounded-full" style={{ background: d.brand[4] }} />
                  <span className="h-1.5 w-2/3 rounded-full" style={{ background: d.ink[6] }} />
                </div>
              </div>
              <div className="bg-ink-950/60 px-2 py-1.5 text-xs text-ink-200">{t(`theme.${id}`)}</div>
            </button>
          );
        })}
      </div>
      <Heading>{t("settings.sessionTree")}</Heading>
      <Row label={t("settings.showHost")}>
        <Switch on={ui.showHost} onChange={(v) => set({ showHost: v })} label={t("settings.showHost")} testId="set-showHost" />
      </Row>
      <Row label={t("settings.showLegend")}>
        <Switch on={ui.showLegend} onChange={(v) => set({ showLegend: v })} label={t("settings.showLegend")} />
      </Row>
      <ResetButton keys={["showHost", "showLegend"]} />
    </div>
  );
}

function TerminalSection() {
  const t = useI18n().t;
  const [ui, set] = useUiSettings();
  const [cleared, setCleared] = useState(false);
  return (
    <div>
      <Heading>{t("settings.text")}</Heading>
      <Row label={t("settings.fontSize")}>
        <label className="flex items-center gap-3 text-xs text-ink-300">
          <input type="range" min={FONT_SIZE.min} max={FONT_SIZE.max} value={ui.fontSize} aria-label={t("settings.fontSize")}
            data-testid="set-fontSize" onChange={(e) => set({ fontSize: Number(e.target.value) })} className="w-40 accent-brand-500" />
          <span className="w-10 tabular-nums">{ui.fontSize} px</span>
        </label>
      </Row>
      <Row label={t("settings.cursor")}>
        <Segmented value={ui.cursorStyle} label={t("settings.cursor")} onChange={(v) => set({ cursorStyle: v })}
          options={CURSOR_STYLES.map((c) => ({ value: c, label: t(`settings.cursorStyle.${c}`) }))} />
      </Row>
      <Row label={t("settings.cursorBlink")}>
        <Switch on={ui.cursorBlink} onChange={(v) => set({ cursorBlink: v })} label={t("settings.cursorBlink")} />
      </Row>
      <Heading>{t("completion.title")}</Heading>
      <Row label={t("completion.enable")} hint={t("completion.enableHint")}>
        <Switch on={ui.completion} onChange={(v) => set({ completion: v })} label={t("completion.enable")} testId="set-completion" />
      </Row>
      <Row label={t("completion.paths")} hint={t("completion.pathsHint")}>
        <Switch on={ui.completion && ui.completionPaths} label={t("completion.paths")} testId="set-completionPaths"
          onChange={(v) => { noSftp.clear(); set(v ? { completion: true, completionPaths: true } : { completionPaths: false }); }} />
      </Row>
      <Row label={t("completion.saved")} hint={t("completion.savedHint")}>
        <button className={btn} disabled={cleared} data-testid="completion-clear"
          onClick={() => { void commandHistory.clear().then(() => setCleared(true)).catch(() => {}); }}>
          {t(cleared ? "completion.cleared" : "completion.clear")}
        </button>
      </Row>
      <Heading>{t("settings.scrollbackClipboard")}</Heading>
      <Row label={t("settings.scrollback")} hint={t("settings.scrollbackHint")}>
        <label className="flex items-center gap-2 text-xs text-ink-400">
          <input type="number" min={SCROLLBACK.min} max={SCROLLBACK.max} step={1000} value={ui.scrollback}
            aria-label={t("settings.scrollback")} className={`${field} w-28`}
            onChange={(e) => set({ scrollback: Number(e.target.value) })} />
          {t("settings.lines")}
        </label>
      </Row>
      <Row label={t("settings.copyOnSelect")}>
        <Switch on={ui.copyOnSelect} onChange={(v) => set({ copyOnSelect: v })} label={t("settings.copyOnSelect")} />
      </Row>
      <Row label={t("settings.rightClickPaste")}>
        <Switch on={ui.rightClickPaste} onChange={(v) => set({ rightClickPaste: v })} label={t("settings.rightClickPaste")} />
      </Row>
      <Row label={t("settings.pasteConfirm")} hint={t("settings.pasteConfirmHint")}>
        <Switch on={ui.pasteConfirm} onChange={(v) => set({ pasteConfirm: v })} label={t("settings.pasteConfirm")} />
      </Row>
      <Row label={t("settings.pasteConfirmLines")} hint={t("settings.pasteConfirmLinesHint")}>
        <input type="number" className={`${field} w-20`} min={PASTE_LINES.min} max={PASTE_LINES.max} value={ui.pasteConfirmLines}
          disabled={!ui.pasteConfirm} aria-label={t("settings.pasteConfirmLines")} data-testid="set-pasteLines"
          onChange={(e) => set({ pasteConfirmLines: Number(e.target.value) })} />
      </Row>
      <ResetButton keys={["fontSize", "cursorStyle", "cursorBlink", "completion", "completionPaths", "scrollback", "copyOnSelect", "rightClickPaste", "pasteConfirm", "pasteConfirmLines"]} />
    </div>
  );
}

function ConnectionSection() {
  const t = useI18n().t;
  const [ui, set] = useUiSettings();
  return (
    <div>
      <Row label={t("settings.autoName")} hint={t("settings.autoNameHint")}>
        <Switch on={ui.autoName} onChange={(v) => set({ autoName: v })} label={t("settings.autoName")} testId="set-autoName" />
      </Row>
      <p className="mt-4 rounded-lg bg-ink-950/50 px-3 py-2.5 text-xs leading-relaxed text-ink-400 ring-1 ring-inset ring-ink-800">
        {t("settings.connectionNote")}
      </p>
      <ResetButton keys={["autoName"]} />
    </div>
  );
}

function KeyboardSection() {
  const t = useI18n().t;
  const rows = useMemo(() => SHORTCUT_LIST, []);
  return (
    <div className="divide-y divide-ink-800/70">
      {rows.map((r) => (
        <div key={r.label} className="flex items-center justify-between py-2 text-[13px]">
          <span className="text-ink-200">{t(r.label as MessageKey)}</span>
          <kbd className="rounded border border-ink-700 bg-ink-800/80 px-2 py-0.5 font-sans text-[11px] text-ink-300">{r.keys}</kbd>
        </div>
      ))}
      <p className="pt-3 text-xs text-ink-500">{t("settings.keyboardNote")}</p>
    </div>
  );
}
