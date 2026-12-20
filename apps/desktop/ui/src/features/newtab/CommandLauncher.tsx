import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Clock, Server, Settings2, TerminalSquare } from "lucide-react";
import { useT } from "../../i18n";
import type { ProfileNode } from "../../ipc/profiles";
import type { Target } from "../../ipc/session";
import { hasCap } from "../../ipc/edition";
import { loggingGet } from "../../ipc/logging";
import { commandTitle, parseCommand } from "./commandLine";
import { Understood, quickTarget, savedRefs } from "./Understood";
import { recentCommands, rememberCommand, useNewTabSettings } from "./settings";

interface Props {
  nodes: ProfileNode[];
  onConnect: (target: Target, title: string, keepOpen?: boolean) => void;
  onConnectProfile: (id: string, keepOpen?: boolean) => void;
  onOpenForm: (command: string) => void;
  onOpenLocal: () => void;
  onSettings: () => void;
}

interface Suggestion {
  command: string;
  label: string;
  note: string;
  kind: "recent" | "saved";
}

const EXAMPLES = ["ssh user@10.0.0.1 -p 2222", "telnet 10.0.0.1", "serial COM3 9600", "open "];

/**
 * Pestaña nueva en modo "Línea de comando" (estilo Xshell): una barra para escribir la
 * conexión, con lo que TermX entendió, recientes y sesiones guardadas.
 */
export function CommandLauncher({ nodes, onConnect, onConnectProfile, onOpenForm, onOpenLocal, onSettings }: Props) {
  const t = useT();
  const [settings] = useNewTabSettings();
  const [cmd, setCmd] = useState("");
  const [sel, setSel] = useState(-1);
  const [recent] = useState(recentCommands);
  const [globalLog, setGlobalLog] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => { loggingGet().then((c) => setGlobalLog(c.enabled)).catch(() => {}); }, []);

  const saved = useMemo(() => savedRefs(nodes), [nodes]);
  const parsed = useMemo(
    () => parseCommand(cmd, saved, { telnet: hasCap("telnet"), serial: hasCap("serial") }),
    [cmd, saved],
  );

  const suggestions = useMemo<Suggestion[]>(() => {
    const q = cmd.trim().toLowerCase();
    const rec = recent.filter((r) => !q || r.toLowerCase().includes(q)).slice(0, 5)
      .map((r) => ({ command: r, label: r, note: t("cmdline.recent"), kind: "recent" as const }));
    const sav = nodes.filter((n) => n.kind === "session")
      .filter((n) => !q || n.name.toLowerCase().includes(q) || (n.settings.host ?? "").includes(q)).slice(0, 6)
      .map((n) => ({ command: `open ${n.name}`, label: n.name, note: n.settings.host ?? "", kind: "saved" as const }));
    return [...rec, ...sav];
  }, [cmd, recent, nodes, t]);
  useEffect(() => setSel(-1), [cmd]);

  const run = (line: string, keepOpen: boolean) => {
    const r = parseCommand(line, saved, { telnet: hasCap("telnet"), serial: hasCap("serial") });
    if (!r?.ok) { setCmd(line); inputRef.current?.focus(); return; }
    rememberCommand(line);
    const c = r.command;
    if (c.kind === "profile") onConnectProfile(c.id, keepOpen);
    else onConnect(quickTarget(c, globalLog), commandTitle(c), keepOpen);
    if (keepOpen) setCmd("");
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" && suggestions.length) {
      e.preventDefault();
      setSel((i) => (i + 1) % suggestions.length);
    } else if (e.key === "ArrowUp" && suggestions.length) {
      e.preventDefault();
      setSel((i) => (i <= 0 ? suggestions.length - 1 : i - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      run(sel >= 0 ? suggestions[sel].command : cmd, e.ctrlKey || e.metaKey);
    } else if (e.key === "Escape" && cmd) {
      e.preventDefault();
      setCmd("");
    }
  };

  const recentList = suggestions.filter((s) => s.kind === "recent");
  const savedList = suggestions.filter((s) => s.kind === "saved");
  const row = (s: Suggestion) => {
    const i = suggestions.indexOf(s);
    return (
      <button key={`${s.kind}:${s.command}`} type="button" role="option" aria-selected={i === sel}
        onMouseEnter={() => setSel(i)} onClick={(e) => run(s.command, e.ctrlKey || e.metaKey)}
        className={`flex w-full items-center gap-2.5 border-t border-ink-800 px-3 py-2 text-left text-sm transition-colors ${i === sel ? "bg-ink-800" : "hover:bg-ink-800/60"}`}>
        {s.kind === "recent" ? <Clock size={14} className="shrink-0 text-ink-500" aria-hidden /> : <Server size={14} className="shrink-0 text-ink-500" aria-hidden />}
        <span className="truncate font-mono text-ink-100">{s.label}</span>
        <span className="ml-auto shrink-0 text-xs text-ink-500">{s.note}</span>
      </button>
    );
  };

  return (
    <div className="h-full overflow-auto bg-[radial-gradient(ellipse_80%_60%_at_50%_0%,color-mix(in_srgb,var(--color-brand-900)_35%,transparent),transparent)]" data-testid="command-launcher">
      <div className="mx-auto w-full max-w-2xl px-6 pb-10 pt-[12vh]">
        <div className="mb-3 flex items-center justify-between text-xs text-ink-500">
          <span>{t("newtab.mode.command")}</span>
          <span className="flex items-center gap-1">
            <button type="button" onClick={onOpenLocal}
              className="flex items-center gap-1.5 rounded-md px-2 py-1 transition-colors hover:bg-ink-800 hover:text-ink-100">
              <TerminalSquare size={14} aria-hidden />{t("newtab.openLocal")}
            </button>
            <button type="button" onClick={onSettings} title={t("newtab.settingsTitle")} aria-label={t("newtab.settingsTitle")}
              data-testid="newtab-settings"
              className="grid h-7 w-7 place-items-center rounded-md transition-colors hover:bg-ink-800 hover:text-ink-100">
              <Settings2 size={15} aria-hidden />
            </button>
          </span>
        </div>
        <div className="flex items-center gap-3 rounded-2xl border border-ink-700 bg-ink-950 pl-4 pr-3 shadow-2xl shadow-black/40 transition focus-within:border-brand-500 focus-within:ring-2 focus-within:ring-brand-500/25">
          <span className="font-mono text-lg font-semibold text-brand-300" aria-hidden>›</span>
          <input ref={inputRef} value={cmd} onChange={(e) => setCmd(e.target.value)} onKeyDown={onKey} autoFocus
            aria-label={t("cmdline.label")} placeholder={t("cmdline.placeholderBig")} data-testid="cmd-input"
            role="combobox" aria-expanded={suggestions.length > 0} aria-controls="cmd-suggestions"
            spellCheck={false} autoCapitalize="off" autoCorrect="off" autoComplete="off"
            className="min-w-0 flex-1 bg-transparent py-4 font-mono text-[17px] text-ink-50 outline-none placeholder:text-ink-500" />
          <kbd className="rounded border border-ink-700 px-1.5 py-px font-sans text-[10px] text-ink-400">Enter</kbd>
        </div>
        {settings.preview && cmd.trim() !== "" && <Understood result={parsed} />}
        <div className="mt-3 flex flex-wrap items-center gap-1.5 text-xs">
          <span className="mr-1 text-ink-500">{t("cmdline.examples")}</span>
          {EXAMPLES.map((ex) => (
            <button key={ex} type="button" onClick={() => { setCmd(ex); inputRef.current?.focus(); }}
              className="rounded-md bg-ink-800/70 px-2 py-1 font-mono text-ink-300 ring-1 ring-inset ring-ink-700 transition hover:text-ink-50 hover:ring-brand-500">
              {ex === "open " ? "open …" : ex}
            </button>
          ))}
        </div>
        {suggestions.length > 0 && (
          <div id="cmd-suggestions" role="listbox" className="mt-4 overflow-hidden rounded-xl bg-ink-900/70 ring-1 ring-inset ring-ink-800">
            {recentList.length > 0 && <h3 className="bg-ink-950/50 px-3 py-1.5 text-[11px] font-semibold text-ink-400">{t("cmdline.recent")}</h3>}
            {recentList.map(row)}
            {savedList.length > 0 && <h3 className="border-t border-ink-800 bg-ink-950/50 px-3 py-1.5 text-[11px] font-semibold text-ink-400">{t("cmdline.saved")}</h3>}
            {savedList.map(row)}
          </div>
        )}
        <p className="mt-5 text-center text-xs text-ink-500">
          {t("cmdline.preferFields")}{" "}
          <button type="button" onClick={() => onOpenForm(cmd)} className="font-medium text-brand-300 hover:text-brand-200">
            {t("cmdline.openForm")}
          </button>
        </p>
      </div>
    </div>
  );
}
