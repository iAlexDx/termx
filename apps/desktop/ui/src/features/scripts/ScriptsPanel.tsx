// Panel de scripts (Pro): Lua embebido o Python del sistema contra la sesión enfocada.
// El script escribe en el equipo igual que el teclado; su registro sale aquí, no en la terminal.
import { useCallback, useEffect, useRef, useState } from "react";
import { FilePlus2, Play, Save, Square, Trash2, X } from "lucide-react";
import { btn, btnPrimary, field } from "../../components/ui";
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

interface Props {
  session: { id: SessionId; name: string } | null;
  allowed: boolean;
  onUpgrade: () => void;
  onClose: () => void;
}

const LINE_STYLE: Record<Line["kind"], string> = {
  log: "text-ink-200",
  sent: "text-brand-300",
  stderr: "text-amber-300",
  ok: "text-emerald-400",
  error: "text-red-400",
  info: "text-ink-500",
};

export function ScriptsPanel({ session, allowed, onUpgrade, onClose }: Props) {
  const t = useT();
  const dialogs = useDialogs();
  const [files, setFiles] = useState<ScriptFile[]>([]);
  const [name, setName] = useState<string | null>(null);
  const [source, setSource] = useState("");
  const [dirty, setDirty] = useState(false);
  const [lines, setLines] = useState<Line[]>([]);
  const [run, setRun] = useState<number | null>(null);
  const [python, setPython] = useState<string | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const logEnd = useRef<HTMLDivElement>(null);

  const fail = useCallback((e: unknown) => setError(errorText(t, asCmdError(e))), [t]);
  const open = useCallback(async (n: string) => {
    try { setSource(await scriptRead(n)); setName(n); setDirty(false); setError(null); } catch (e) { fail(e); }
  }, [fail]);

  useEffect(() => {
    scriptsList().then((fs) => { setFiles(fs); if (fs.length) void open(fs[0].name); }).catch(fail);
    scriptsPython().then(setPython).catch(() => setPython(null));
  }, [open, fail]);
  useEffect(() => { logEnd.current?.scrollIntoView({ block: "end" }); }, [lines]);

  const push = (l: Line) => setLines((ls) => [...ls.slice(-999), l]);

  const save = async () => {
    if (!name) return;
    try { setFiles(await scriptSave(name, source)); setDirty(false); } catch (e) { fail(e); }
  };
  const create = async () => {
    const n = await dialogs.prompt({ title: t("scripts.new"), label: t("scripts.newName"), initial: "nuevo.lua" });
    if (!n) return;
    const lang = languageOf(n);
    if (!lang) return setError(t("scripts.badName"));
    const body = lang === "lua" ? t("scripts.templateLua") : t("scripts.templatePython");
    try { setFiles(await scriptSave(n, body)); await open(n); } catch (e) { fail(e); }
  };
  const remove = async () => {
    if (!name || !await dialogs.confirm(t("scripts.deleteTitle"), t("scripts.deleteConfirm", { name }), { danger: true })) return;
    try {
      const fs = await scriptDelete(name);
      setFiles(fs);
      if (fs.length) await open(fs[0].name); else { setName(null); setSource(""); }
    } catch (e) { fail(e); }
  };

  const start = async () => {
    if (!session || !name) return;
    const lang = languageOf(name);
    if (!lang) return;
    if (dirty) await save();
    setLines([{ kind: "info", text: t("scripts.started", { name, session: session.name }) }]);
    setError(null);
    const onEvent = (e: ScriptEvent) => {
      switch (e.type) {
        case "log": push({ kind: "log", text: e.text }); break;
        case "sent": push({ kind: "sent", text: `→ ${e.text.replace(/\r/g, "⏎")}` }); break;
        case "stderr": push({ kind: "stderr", text: e.text }); break;
        case "finished": {
          const secs = (e.elapsedMs / 1000).toFixed(1);
          push(e.cancelled ? { kind: "info", text: t("scripts.cancelled", { secs }) }
            : e.ok ? { kind: "ok", text: t("scripts.finished", { secs }) }
            : { kind: "error", text: t("scripts.failed", { error: e.error ?? "?" }) });
          setRun(null);
          break;
        }
      }
    };
    try { setRun(await scriptRun(session.id, name, lang, source, onEvent)); } catch (e) { fail(e); setRun(null); }
  };

  const lang = name ? languageOf(name) : null;
  return (
    <aside aria-label={t("scripts.title")} data-testid="scripts-panel"
      className="flex w-[30rem] shrink-0 flex-col border-l border-ink-800/80 bg-ink-900 text-sm">
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-ink-800/80 px-4">
        <span className="font-semibold tracking-tight text-ink-50">{t("scripts.title")}</span>
        <button onClick={onClose} aria-label={t("common.close")}
          className="grid h-7 w-7 place-items-center rounded-md text-ink-500 hover:bg-ink-800 hover:text-ink-100"><X size={16} aria-hidden /></button>
      </div>
      {!allowed && (
        <div className="m-3 space-y-2 rounded-md border border-brand-500/30 bg-brand-500/5 p-3" data-testid="needs-pro">
          <p className="text-ink-200">{t("license.needsPro", { feature: t("license.feature.scripting") })}</p>
          <button className={btnPrimary} onClick={onUpgrade}>{t("license.seePlans")}</button>
        </div>
      )}
      <div className="flex items-center gap-2 border-b border-ink-800/80 px-3 py-2">
        <select className={`${field} min-w-0 flex-1`} value={name ?? ""} aria-label={t("scripts.file")}
          onChange={async (e) => {
            if (dirty && !await dialogs.confirm(t("scripts.unsavedTitle"), t("scripts.unsaved"))) return;
            void open(e.target.value);
          }}>
          {files.map((f) => <option key={f.name} value={f.name}>{f.name}</option>)}
        </select>
        <button className={btn} onClick={create} title={t("scripts.new")} aria-label={t("scripts.new")}><FilePlus2 size={14} aria-hidden /></button>
        <button className={btn} onClick={save} disabled={!dirty} title={t("common.save")} aria-label={t("common.save")}><Save size={14} aria-hidden /></button>
        <button className={btn} onClick={remove} disabled={!name} title={t("common.delete")} aria-label={t("common.delete")}><Trash2 size={14} aria-hidden /></button>
      </div>
      <textarea value={source} spellCheck={false} wrap="off" aria-label={t("scripts.editor")} data-testid="script-editor"
        onChange={(e) => { setSource(e.target.value); setDirty(true); }}
        onKeyDown={(e) => {
          if ((e.ctrlKey || e.metaKey) && e.key === "s") { e.preventDefault(); void save(); }
          if (e.key === "Tab") {
            e.preventDefault();
            const el = e.currentTarget, a = el.selectionStart;
            setSource(source.slice(0, a) + "  " + source.slice(el.selectionEnd)); setDirty(true);
            requestAnimationFrame(() => { el.selectionStart = el.selectionEnd = a + 2; });
          }
        }}
        className="min-h-0 flex-[3] resize-none bg-ink-950 px-3 py-2 font-mono text-[12.5px] leading-5 text-ink-100 outline-none" />
      <div className="flex items-center gap-2 border-y border-ink-800/80 px-3 py-2">
        {run === null ? (
          <button className={btnPrimary} onClick={start} disabled={!session || !name || !allowed || (lang === "python" && !python)}
            data-testid="script-run"><Play size={14} aria-hidden />{t("scripts.run")}</button>
        ) : (
          <button className={btn} onClick={() => void scriptCancel(run)} data-testid="script-cancel"><Square size={14} aria-hidden />{t("scripts.cancel")}</button>
        )}
        <span className="min-w-0 truncate text-xs text-ink-500">
          {!session ? t("scripts.noSession")
            : lang === "python" ? (python === null ? t("scripts.noPython") : python ?? "…")
            : t("scripts.luaInfo")}
          {session && ` · ${session.name}`}
        </span>
      </div>
      {error && <p className="px-3 py-1 text-red-400">{error}</p>}
      <div className="min-h-0 flex-[2] overflow-auto px-3 py-2 font-mono text-xs leading-5" data-testid="script-log">
        {lines.map((l, i) => <div key={i} className={`whitespace-pre-wrap ${LINE_STYLE[l.kind]}`}>{l.text}</div>)}
        <div ref={logEnd} />
      </div>
    </aside>
  );
}
