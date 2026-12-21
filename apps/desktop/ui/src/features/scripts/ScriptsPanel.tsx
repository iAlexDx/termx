// Scripts (Pro) en el panel bajo la terminal: Lua embebido o Python del sistema contra la sesión enfocada
// (o contra todas las marcadas si Multi-Exec está activo). El script escribe en el equipo igual que
// el teclado; su registro sale abajo, fijo, no en la terminal.
import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronDown, ChevronRight, Play, Plus, Save, Square, Trash2 } from "lucide-react";
import { btn, btnPrimary } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  languageOf, scriptCancel, scriptDelete, scriptRead, scriptRun, scriptSave, scriptsList, scriptsPython,
  type ScriptEvent, type ScriptFile,
} from "../../ipc/scripts";
import type { SessionId } from "../../ipc/session";
import { useDialogs } from "../dialogs/Dialogs";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";

interface Line {
  kind: "log" | "sent" | "stderr" | "ok" | "error" | "info";
  text: string;
}

export interface ScriptTarget { id: SessionId; name: string }

interface Props {
  /** Sesiones donde corre el script: la enfocada, o las marcadas en Multi-Exec. */
  targets: ScriptTarget[];
  multi: boolean;
  allowed: boolean;
  onUpgrade: () => void;
}

const LINE_STYLE: Record<Line["kind"], string> = {
  log: "text-ink-200",
  sent: "text-brand-300",
  stderr: "text-amber-300",
  ok: "text-emerald-400",
  error: "text-red-400",
  info: "text-ink-500",
};

/** Descripción = primer comentario del script (`-- …` en Lua, `# …` en Python). */
export function scriptDescription(source: string): string {
  for (const raw of source.split(/\r?\n/)) {
    const l = raw.trim();
    if (!l || l.startsWith("#!")) continue;
    const m = /^(?:--|#)\s*(.+)$/.exec(l);
    return m ? m[1].trim() : "";
  }
  return "";
}

export function ScriptsPanel({ targets, multi, allowed, onUpgrade }: Props) {
  const t = useT();
  const dialogs = useDialogs();
  const [files, setFiles] = useState<ScriptFile[]>([]);
  const [sources, setSources] = useState<Record<string, string>>({});
  const [open, setOpen] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [runs, setRuns] = useState<Record<string, number[]>>({});
  const [lines, setLines] = useState<Line[]>([]);
  const [python, setPython] = useState<string | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const logEnd = useRef<HTMLDivElement>(null);

  const fail = useCallback((e: unknown) => setError(errorText(t, asCmdError(e))), [t]);
  const load = useCallback(async (fs: ScriptFile[]) => {
    setFiles(fs);
    const entries = await Promise.all(fs.map(async (f) => [f.name, await scriptRead(f.name).catch(() => "")] as const));
    setSources(Object.fromEntries(entries));
  }, []);

  useEffect(() => {
    scriptsList().then(load).catch(fail);
    scriptsPython().then(setPython).catch(() => setPython(null));
  }, [load, fail]);
  useEffect(() => { logEnd.current?.scrollIntoView({ block: "end" }); }, [lines]);

  const push = (l: Line) => setLines((ls) => [...ls.slice(-999), l]);
  const dirty = open !== null && draft !== (sources[open] ?? "");

  const toggleCode = async (name: string) => {
    if (open === name) {
      if (dirty && !await dialogs.confirm(t("scripts.unsavedTitle"), t("scripts.unsaved"))) return;
      setOpen(null);
      return;
    }
    if (dirty && !await dialogs.confirm(t("scripts.unsavedTitle"), t("scripts.unsaved"))) return;
    setOpen(name);
    setDraft(sources[name] ?? "");
  };
  const save = async () => {
    if (!open) return;
    try { await load(await scriptSave(open, draft)); setError(null); } catch (e) { fail(e); }
  };
  const create = async () => {
    const n = await dialogs.prompt({ title: t("scripts.new"), label: t("scripts.newName"), initial: "nuevo.lua" });
    if (!n) return;
    const lang = languageOf(n);
    if (!lang) return setError(t("scripts.badName"));
    const body = lang === "lua" ? t("scripts.templateLua") : t("scripts.templatePython");
    try { await load(await scriptSave(n, body)); setOpen(n); setDraft(body); setError(null); } catch (e) { fail(e); }
  };
  const remove = async (name: string) => {
    if (!await dialogs.confirm(t("scripts.deleteTitle"), t("scripts.deleteConfirm", { name }), { danger: true })) return;
    try { await load(await scriptDelete(name)); if (open === name) setOpen(null); } catch (e) { fail(e); }
  };

  const start = async (name: string) => {
    const lang = languageOf(name);
    if (!lang || !targets.length) return;
    let source = sources[name] ?? "";
    if (open === name && dirty) { await save(); source = draft; }
    setError(null);
    const prefix = (s: ScriptTarget) => (targets.length > 1 ? `[${s.name}] ` : "");
    for (const s of targets) {
      push({ kind: "info", text: t("scripts.started", { name, session: s.name }) });
      let id = -1;
      const onEvent = (e: ScriptEvent) => {
        switch (e.type) {
          case "log": push({ kind: "log", text: prefix(s) + e.text }); break;
          case "sent": push({ kind: "sent", text: `${prefix(s)}→ ${e.text.replace(/\r/g, "⏎")}` }); break;
          case "stderr": push({ kind: "stderr", text: prefix(s) + e.text }); break;
          case "finished": {
            const secs = (e.elapsedMs / 1000).toFixed(1);
            push(e.cancelled ? { kind: "info", text: prefix(s) + t("scripts.cancelled", { secs }) }
              : e.ok ? { kind: "ok", text: prefix(s) + t("scripts.finished", { secs }) }
              : { kind: "error", text: prefix(s) + t("scripts.failed", { error: e.error ?? "?" }) });
            setRuns((r) => ({ ...r, [name]: (r[name] ?? []).filter((x) => x !== id) }));
            break;
          }
        }
      };
      try {
        id = await scriptRun(s.id, name, lang, source, onEvent);
        setRuns((r) => ({ ...r, [name]: [...(r[name] ?? []), id] }));
      } catch (e) { fail(e); }
    }
  };
  const stop = (name: string) => { for (const id of runs[name] ?? []) void scriptCancel(id); };

  const runLabel = !targets.length ? t("scripts.noSession")
    : multi && targets.length > 1 ? t("scripts.runAll", { n: targets.length })
    : t("scripts.runIn", { session: targets[0].name });

  return (
    <div aria-label={t("scripts.title")} data-testid="scripts-panel" className="flex min-h-0 flex-1 text-[13px]">
      <div className="grid min-h-0 min-w-0 flex-1 content-start gap-2 overflow-y-auto p-2" data-testid="script-list"
        style={{ gridTemplateColumns: "repeat(auto-fill, minmax(250px, 1fr))" }}>
        {!allowed && (
          <div className="col-span-full flex items-center gap-3 rounded-md border border-brand-500/30 bg-brand-500/5 px-3 py-2" data-testid="needs-pro">
            <p className="flex-1 text-ink-200">{t("license.needsPro", { feature: t("license.feature.scripting") })}</p>
            <button className={btnPrimary} onClick={onUpgrade}>{t("license.seePlans")}</button>
          </div>
        )}
        {error && <p className="col-span-full text-xs text-red-400">{error}</p>}
        {files.map((f) => {
          const running = (runs[f.name] ?? []).length > 0;
          const expanded = open === f.name;
          const noPy = f.language === "python" && python === null;
          return (
            <div key={f.name} data-script={f.name} className={`flex flex-col rounded-md border bg-ink-950 px-2.5 py-2 ${expanded ? "col-span-full" : ""} ${running ? "border-brand-500/60" : "border-ink-800/80"}`}>
              <div className="flex items-center gap-2">
                <span className="min-w-0 flex-1 truncate font-mono text-xs font-semibold text-ink-100">{f.name}</span>
                <span className={`rounded px-1.5 py-px text-[10px] font-semibold uppercase ${f.language === "lua" ? "bg-brand-500/15 text-brand-300" : "bg-amber-500/15 text-amber-300"}`}>
                  {f.language === "lua" ? "Lua" : "Python"}
                </span>
                <button onClick={() => void remove(f.name)} title={t("common.delete")} aria-label={t("common.delete")}
                  className="grid h-6 w-6 place-items-center rounded text-ink-500 hover:bg-ink-800 hover:text-red-300"><Trash2 size={13} aria-hidden /></button>
              </div>
              <p className="mt-1 line-clamp-2 flex-1 text-[11px] text-ink-400">
                {scriptDescription(sources[f.name] ?? "") || (f.language === "lua" ? t("scripts.luaInfo") : python ?? t("scripts.noPython"))}
              </p>
              <div className="mt-2 flex items-center gap-1.5">
                <button className={btn} onClick={() => void toggleCode(f.name)} aria-expanded={expanded} data-testid="script-code">
                  {expanded ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden />}{expanded ? t("scripts.hideCode") : t("scripts.viewCode")}
                </button>
                <span className="flex-1" />
                {running ? (
                  <button className={btn} onClick={() => stop(f.name)} data-testid="script-cancel"><Square size={13} aria-hidden />{t("scripts.cancel")}</button>
                ) : (
                  <button className={`${btnPrimary} min-w-0 max-w-[60%]`} onClick={() => void start(f.name)} data-testid="script-run"
                    disabled={!targets.length || !allowed || noPy} title={noPy ? t("scripts.noPython") : runLabel}>
                    <Play size={13} aria-hidden /><span className="truncate">{runLabel}</span>
                  </button>
                )}
              </div>
              {expanded && (
                <div className="mt-2 space-y-1.5">
                  <textarea value={draft} spellCheck={false} wrap="off" aria-label={t("scripts.editor")} data-testid="script-editor"
                    onChange={(e) => setDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if ((e.ctrlKey || e.metaKey) && e.key === "s") { e.preventDefault(); void save(); }
                      if (e.key === "Tab") {
                        e.preventDefault();
                        const el = e.currentTarget, a = el.selectionStart;
                        setDraft(draft.slice(0, a) + "  " + draft.slice(el.selectionEnd));
                        requestAnimationFrame(() => { el.selectionStart = el.selectionEnd = a + 2; });
                      }
                    }}
                    className="h-40 w-full resize-y rounded border border-ink-800 bg-ink-950 px-2 py-1.5 font-mono text-[12px] leading-5 text-ink-100 outline-none focus:border-brand-500/60" />
                  <button className={btn} onClick={() => void save()} disabled={!dirty}><Save size={13} aria-hidden />{t("common.save")}</button>
                </div>
              )}
            </div>
          );
        })}
        <button onClick={() => void create()} data-testid="script-new" title={t("scripts.intro")}
          className="flex min-h-16 items-center justify-center gap-1.5 rounded-md border border-dashed border-ink-700 px-3 py-2 text-xs text-ink-300 transition-colors hover:border-brand-500/60 hover:text-brand-200">
          <Plus size={13} aria-hidden />{t("scripts.newBtn")}
        </button>
      </div>
      <div className="flex min-h-0 w-[38%] shrink-0 flex-col border-l border-ink-800/80 bg-ink-950">
        <div className="flex h-[30px] shrink-0 items-center gap-2 px-2.5 text-[10.5px] font-semibold uppercase tracking-wider text-ink-400">
          <span className="flex-1">{t("scripts.log")}</span>
          <span className="truncate font-medium normal-case tracking-normal">{targets.length ? targets.map((x) => x.name).join(", ") : ""}</span>
          {lines.length > 0 && <button onClick={() => setLines([])} className="font-medium normal-case tracking-normal hover:text-ink-200">{t("scripts.clear")}</button>}
        </div>
        <div className="min-h-0 flex-1 overflow-auto px-2.5 pb-2 font-mono text-[11px] leading-[1.55]" data-testid="script-log">
          {lines.length === 0 && <div className="font-sans text-ink-500">{t("scripts.logEmpty")}</div>}
          {lines.map((l, i) => <div key={i} className={`whitespace-pre-wrap ${LINE_STYLE[l.kind]}`}>{l.text}</div>)}
          <div ref={logEnd} />
        </div>
      </div>
    </div>
  );
}
