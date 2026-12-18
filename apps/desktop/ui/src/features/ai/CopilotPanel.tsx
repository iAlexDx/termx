// Panel copiloto: pregunta en lenguaje natural → comandos del fabricante detectado.
// Cada comando se INSERTA en la línea de la sesión (sin Enter); nunca se ejecuta solo.
// Chunk diferido: no se descarga mientras la IA esté apagada.
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { asCmdError } from "../../ipc/error";
import { aiInsert, aiSuggest, type CopilotAnswer, type CopilotTask, type Risk } from "../../ipc/ai";
import type { Fingerprint, SessionId } from "../../ipc/session";
import { VENDOR_NAMES } from "../../app/vendors";
import { useI18n, type MessageKey, type Translate } from "../../i18n";
import { errorText } from "../../i18n/errors";
import { modeOf } from "../fingerprint/VendorBadge";

export interface CopilotSession {
  id: SessionId;
  name: string;
  fingerprint?: Fingerprint;
}

interface Entry {
  key: number;
  /** Sesión a la que se preguntó: sus comandos solo se insertan en ella. */
  sessionId: SessionId;
  task: CopilotTask;
  pending: boolean;
  answer?: CopilotAnswer;
  error?: string;
}

interface Props {
  model: string | null;
  session: CopilotSession | null;
  /** Cambia cada vez que la paleta pide "explicar el último error". */
  explainRequest: number;
  onOpenSettings: () => void;
  onClose: () => void;
}

const RISK_STYLE: Record<Risk, string> = {
  low: "",
  config: "bg-amber-500/20 text-amber-300",
  destructive: "bg-red-600 text-white font-bold",
};

let nextKey = 1;

function contextText(t: Translate, a: CopilotAnswer): string {
  const c = a.context;
  return t("ai.contextUsed", {
    vendor: VENDOR_NAMES[c.vendor] ?? t("ai.unknownVendor"),
    mode: t(`modes.${modeOf({ mode: c.mode } as Fingerprint)}`),
    host: c.hostname ? ` · ${c.hostname}` : "",
    n: c.lines,
  });
}

/** Devuelve el foco al terminal del panel enfocado, con el comando ya escrito. */
const focusTerminal = () =>
  document.querySelector<HTMLTextAreaElement>("[data-pane-focused] .xterm-helper-textarea")?.focus();

export default function CopilotPanel({ model, session, explainRequest, onOpenSettings, onClose }: Props) {
  const { t, lang } = useI18n();
  const [text, setText] = useState("");
  const [entries, setEntries] = useState<Entry[]>([]);
  /** Comando destructivo a la espera de la segunda confirmación: `entry:index`. */
  const [arming, setArming] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ key: MessageKey } | { text: string } | null>(null);
  const cancelled = useRef(new Set<number>());
  const busy = entries.some((e) => e.pending);
  // Cada sesión ve solo sus preguntas: nunca se inserta en un equipo lo pensado para otro.
  const visible = entries.filter((e) => e.sessionId === session?.id);

  const ask = (task: CopilotTask) => {
    if (!session || busy) return;
    const key = nextKey++;
    setEntries((es) => [{ key, sessionId: session.id, task, pending: true }, ...es].slice(0, 30));
    setArming(null);
    aiSuggest(session.id, task, lang)
      .then((answer) => !cancelled.current.has(key)
        && setEntries((es) => es.map((e) => (e.key === key ? { ...e, pending: false, answer } : e))))
      .catch((err) => !cancelled.current.has(key)
        && setEntries((es) => es.map((e) => (e.key === key ? { ...e, pending: false, error: errorText(t, asCmdError(err)) } : e))));
  };

  const submit = () => {
    const request = text.trim();
    if (!request) return;
    ask({ type: "translate", request });
    setText("");
  };

  const lastExplain = useRef(0);
  useEffect(() => {
    if (explainRequest > 0 && explainRequest !== lastExplain.current) {
      lastExplain.current = explainRequest;
      ask({ type: "explain_error" });
    }
  });

  const cancel = (key: number) => {
    cancelled.current.add(key);
    setEntries((es) => es.filter((e) => e.key !== key));
  };

  const insert = async (entry: Entry, i: number, cmd: { text: string; risk: Risk }) => {
    if (!session || entry.sessionId !== session.id) return;
    const id = `${entry.key}:${i}`;
    if (cmd.risk === "destructive" && arming !== id) { setArming(id); return; }
    setArming(null);
    try {
      await aiInsert(session.id, cmd.text);
      setNotice({ key: "ai.inserted" });
      focusTerminal();
    } catch (e) {
      setNotice({ text: errorText(t, asCmdError(e)) });
    }
  };

  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); submit(); }
  };

  return (
    <aside aria-label={t("ai.copilot")} data-testid="copilot-panel"
      className="flex w-96 shrink-0 flex-col border-l border-neutral-800 bg-neutral-900/60 text-sm">
      <div className="flex items-center justify-between border-b border-neutral-800 px-3 py-2">
        <span className="font-semibold">{t("ai.copilot")}</span>
        <span className="flex items-center gap-2">
          <button onClick={onOpenSettings} className="truncate text-xs text-neutral-500 hover:text-neutral-200"
            title={t("ai.settingsTitle")}>{model ?? "?"} ⚙</button>
          <button onClick={onClose} aria-label={t("common.close")} className="text-neutral-500 hover:text-neutral-200">×</button>
        </span>
      </div>

      {!session ? (
        <p className="p-3 text-neutral-500">{t("ai.noSession")}</p>
      ) : (
        <div className="space-y-2 border-b border-neutral-800 p-2">
          <textarea value={text} onChange={(e) => setText(e.target.value)} onKeyDown={onKey} rows={2}
            data-testid="copilot-input" placeholder={t("ai.placeholder", { name: session.fingerprint?.hostname ?? session.name })}
            className="w-full resize-none rounded border border-neutral-700 bg-neutral-900 px-2 py-1.5 outline-none placeholder:text-neutral-500 focus:border-sky-500" />
          <div className="flex gap-2">
            <button onClick={submit} disabled={busy || !text.trim()} data-testid="copilot-ask"
              className="rounded bg-sky-600 px-3 py-1 text-xs font-medium hover:bg-sky-500 disabled:opacity-50">{t("ai.ask")}</button>
            <button onClick={() => ask({ type: "explain_error" })} disabled={busy} data-testid="copilot-explain"
              className="rounded bg-neutral-800 px-3 py-1 text-xs font-medium hover:bg-neutral-700 disabled:opacity-50">{t("ai.explainError")}</button>
          </div>
        </div>
      )}

      <div className="min-h-0 flex-1 space-y-3 overflow-auto p-2">
        {visible.length === 0 && session && <p className="text-xs text-neutral-500">{t("ai.emptyHint")}</p>}
        {visible.map((e) => (
          <div key={e.key} className="space-y-1.5 rounded border border-neutral-800 p-2" data-testid="copilot-entry">
            <div className="text-xs text-neutral-400">
              {e.task.type === "translate" ? `› ${e.task.request}` : `› ${t("ai.explainError")}`}
            </div>
            {e.pending && (
              <div className="flex items-center justify-between text-xs text-sky-300">
                <span className="animate-pulse">{t("ai.thinking")}</span>
                <button onClick={() => cancel(e.key)} className="text-neutral-400 hover:text-neutral-200">{t("common.cancel")}</button>
              </div>
            )}
            {e.error && <p className="text-xs text-red-400">{e.error}</p>}
            {e.answer && (
              <>
                <div className="text-[11px] text-neutral-500" data-testid="copilot-context">{contextText(t, e.answer)}</div>
                {e.answer.risk !== "low" && (
                  <div data-testid="copilot-risk" data-risk={e.answer.risk}
                    className={`rounded px-2 py-1 text-xs ${e.answer.risk === "destructive" ? "bg-red-950/60 text-red-300" : "bg-amber-950/40 text-amber-300"}`}>
                    {t(`ai.riskBanner.${e.answer.risk}`)}
                  </div>
                )}
                {e.answer.explanation && <p className="whitespace-pre-wrap text-neutral-200" data-testid="copilot-explanation">{e.answer.explanation}</p>}
                {e.answer.commands.length > 0 && (
                  <ul className="space-y-1">
                    {e.answer.commands.map((c, i) => {
                      const armed = arming === `${e.key}:${i}`;
                      return (
                        <li key={i} className="flex items-center gap-1.5" data-testid="copilot-command" data-risk={c.risk}>
                          <code className="min-w-0 flex-1 break-all rounded bg-neutral-950 px-1.5 py-0.5 font-mono text-xs text-neutral-100">{c.text}</code>
                          {c.risk !== "low" && (
                            <span className={`shrink-0 rounded px-1 text-[10px] leading-4 ${RISK_STYLE[c.risk]}`}>{t(`ai.risk.${c.risk}`)}</span>
                          )}
                          <button onClick={() => void navigator.clipboard?.writeText(c.text)} title={t("ai.copy")} aria-label={t("ai.copy")}
                            className="shrink-0 text-xs text-neutral-500 hover:text-neutral-200">⧉</button>
                          <button onClick={() => void insert(e, i, c)} data-testid="copilot-insert"
                            className={`shrink-0 rounded px-1.5 py-0.5 text-xs font-medium ${armed ? "bg-red-700 hover:bg-red-600" : "bg-neutral-800 hover:bg-neutral-700"}`}>
                            {armed ? t("ai.confirmInsert") : t("ai.insert")}
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </>
            )}
          </div>
        ))}
      </div>

      <div className="border-t border-neutral-800 px-3 py-1.5 text-[11px] text-neutral-500" data-testid="copilot-notice">
        {!notice ? t("ai.neverExecutes") : "key" in notice ? t(notice.key) : notice.text}
      </div>
    </aside>
  );
}
