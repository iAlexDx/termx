import { useEffect, useState, type FormEvent } from "react";
import { KeyRound } from "lucide-react";
import { Label, Modal, btn, btnPrimary, input } from "../../components/ui";
import { useT } from "../../i18n";
import { answerAuth, onAuthPrompt, onAuthPromptExpired, onSecurityKeyTouch, type AuthPrompt } from "../../ipc/auth";

/**
 * Lo que el servidor o la llave física piden al conectar: código de doble factor, segunda
 * contraseña, PIN y el aviso de tocar la llave. Varias preguntas se muestran en cola.
 */
export function AuthPromptDialog() {
  const t = useT();
  const [queue, setQueue] = useState<AuthPrompt[]>([]);
  /** Equipos que esperan el toque. Dos sesiones al mismo equipo cuentan dos veces. */
  const [touching, setTouching] = useState<string[]>([]);

  useEffect(() => {
    const drop = (id: number) => setQueue((q) => q.filter((p) => p.promptId !== id));
    const subs = [
      onAuthPrompt((p) => setQueue((q) => [...q, p])),
      onAuthPromptExpired(drop),
      onSecurityKeyTouch(({ host, waiting }) => setTouching((hosts) => {
        if (waiting) return [...hosts, host];
        const i = hosts.indexOf(host);
        return i < 0 ? hosts : hosts.filter((_, j) => j !== i);
      })),
    ];
    return () => { for (const s of subs) void s.then((un) => un()); };
  }, []);

  const current = queue[0];
  return (
    <>
      {current && (
        <Question key={current.promptId} prompt={current} onAnswer={(answers) => {
          void answerAuth(current.promptId, answers);
          setQueue((q) => q.filter((p) => p !== current));
        }} />
      )}
      {touching.length > 0 && (
        <div role="status" data-testid="touch-key"
          className="fixed bottom-12 left-1/2 z-50 flex -translate-x-1/2 items-center gap-3 rounded-xl border border-brand-500/40 bg-ink-900 px-4 py-3 text-sm text-ink-100 shadow-2xl shadow-black/60">
          <KeyRound size={18} className="animate-pulse text-brand-300" aria-hidden />
          {t("access.touch", { host: touching[0] })}
        </div>
      )}
    </>
  );
}

function Question({ prompt, onAnswer }: { prompt: AuthPrompt; onAnswer: (answers: string[] | null) => void }) {
  const t = useT();
  const [values, setValues] = useState(() => prompt.fields.map(() => ""));
  const target = `${prompt.user}@${prompt.host}${prompt.port === 22 ? "" : `:${prompt.port}`}`;
  const title = prompt.kind === "pin" ? t("access.pinTitle")
    : prompt.kind === "password" ? t("access.passwordTitle") : t("access.serverTitle");
  const label = (text: string) =>
    prompt.kind === "pin" ? t("access.pinLabel")
      : prompt.kind === "password" ? t("access.passwordLabel")
      // El texto del servidor, sin los dos puntos finales.
      : text.trim().replace(/[:：]$/, "") || t("access.answer");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    onAnswer(values);
  };
  return (
    <Modal title={title} onClose={() => onAnswer(null)}>
      <form onSubmit={submit} className="space-y-3 text-sm" data-testid="auth-prompt">
        <p className="text-ink-300">
          {t(prompt.kind === "pin" ? "access.pinBody" : prompt.kind === "password" ? "access.passwordBody" : "access.serverBody", { target })}
        </p>
        {/* Texto del servidor: siempre como texto plano. */}
        {(prompt.title || prompt.instructions) && (
          <p className="max-h-40 overflow-auto whitespace-pre-wrap rounded-md border border-ink-800 bg-ink-950/60 p-2 font-mono text-xs text-ink-300">
            {[prompt.title, prompt.instructions].filter(Boolean).join("\n")}
          </p>
        )}
        {prompt.retry && <p className="text-red-400">{t("access.pinWrong")}</p>}
        {prompt.fields.map((f, i) => (
          <Label key={i} text={label(f.prompt)}>
            <input className={input} autoFocus={i === 0} type={f.echo ? "text" : "password"} autoComplete="off" spellCheck={false}
              value={values[i]} onChange={(e) => setValues(values.map((v, j) => (j === i ? e.target.value : v)))} />
          </Label>
        ))}
        <div className="flex justify-end gap-2 pt-1">
          <button type="button" className={btn} onClick={() => onAnswer(null)}>{t("common.cancel")}</button>
          <button type="submit" className={btnPrimary}>{t("access.continue")}</button>
        </div>
      </form>
    </Modal>
  );
}
