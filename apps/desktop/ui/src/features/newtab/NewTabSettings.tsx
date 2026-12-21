import { useEffect, useState } from "react";
import { Command, FileText, TerminalSquare } from "lucide-react";
import { Modal, field } from "../../components/ui";
import { useT } from "../../i18n";
import { NEW_TAB_MODES, localShells, useNewTabSettings, type NewTabMode, type ShellInfo } from "./settings";

const ICON: Record<NewTabMode, typeof FileText> = { form: FileText, command: Command, local: TerminalSquare };

/** Qué abre el botón +, qué shell usa la terminal local y cómo se comporta la línea de comando. */
export function NewTabSettings({ onClose }: { onClose: () => void }) {
  const t = useT();
  const [s, set] = useNewTabSettings();
  const [shells, setShells] = useState<ShellInfo[]>([]);
  useEffect(() => { void localShells().then(setShells); }, []);

  return (
    <Modal title={t("newtab.settingsTitle")} onClose={onClose} wide>
      <div className="space-y-5" data-testid="newtab-settings-panel">
        <section>
          <h3 className="mb-2 text-[13px] font-semibold text-ink-200">{t("newtab.openWith")}</h3>
          <div role="radiogroup" aria-label={t("newtab.openWith")} className="grid grid-cols-3 gap-2.5">
            {NEW_TAB_MODES.map((m) => {
              const Icon = ICON[m];
              const on = s.mode === m;
              return (
                <button key={m} type="button" role="radio" aria-checked={on} data-mode={m} onClick={() => set({ mode: m })}
                  className={`rounded-xl p-3 text-left transition ${on ? "bg-brand-500/10 ring-2 ring-inset ring-brand-500" : "bg-ink-950/50 ring-1 ring-inset ring-ink-700 hover:ring-ink-500"}`}>
                  <span className="flex items-center gap-2 text-[13px] font-medium text-ink-50">
                    <Icon size={15} className={on ? "text-brand-300" : "text-ink-400"} aria-hidden />
                    {t(`newtab.mode.${m}`)}
                  </span>
                  {m === "local" && (
                    <span className="mt-1 inline-block rounded bg-brand-500/15 px-1.5 py-px text-[10px] font-semibold text-brand-300">{t("newtab.default")}</span>
                  )}
                  <span className="mt-1.5 block text-xs leading-relaxed text-ink-400">{t(`newtab.modeHint.${m}`)}</span>
                </button>
              );
            })}
          </div>
        </section>

        <section className="space-y-2.5">
          <h3 className="text-[13px] font-semibold text-ink-200">{t("newtab.localSection")}</h3>
          <label className="flex items-center justify-between gap-3 text-sm">
            <span className="text-ink-300">{t("newtab.shell")}</span>
            <select className={`${field} w-64`} value={s.localShell} data-testid="local-shell"
              onChange={(e) => set({ localShell: e.target.value })}>
              {shells.map((sh, i) => (
                <option key={sh.id} value={i === 0 ? "" : sh.id}>{sh.name}{i === 0 ? ` (${t("newtab.default")})` : ""}</option>
              ))}
            </select>
          </label>
          <label className="flex items-start gap-2 text-sm text-ink-300">
            <input type="checkbox" className="mt-0.5" checked={s.intercept} onChange={(e) => set({ intercept: e.target.checked })} />
            <span>
              {t("newtab.intercept")}
              <span className="block text-xs text-ink-500">{t("newtab.interceptHint")}</span>
            </span>
          </label>
        </section>

        <section className="space-y-2.5">
          <h3 className="text-[13px] font-semibold text-ink-200">{t("newtab.commandSection")}</h3>
          <label className="flex items-center gap-2 text-sm text-ink-300">
            <input type="checkbox" checked={s.preview} onChange={(e) => set({ preview: e.target.checked })} />
            {t("newtab.preview")}
          </label>
          <p className="rounded-lg bg-ink-950/60 px-3 py-2 font-mono text-[11.5px] leading-relaxed text-ink-400 ring-1 ring-inset ring-ink-800">
            {t("newtab.syntax")}
          </p>
        </section>
      </div>
    </Modal>
  );
}
