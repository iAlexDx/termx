// Diálogos que devuelven una promesa: cualquier componente puede pedir una contraseña
// o que se desbloquee la bóveda y esperar la respuesta.
import { createContext, useCallback, useContext, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Modal, btn, btnDanger, btnPrimary, input } from "../../components/ui";
import { VaultUnlock } from "../vault/VaultUnlock";
import { useT } from "../../i18n";

interface PromptOptions {
  title: string;
  label: string;
  secret?: boolean;
  initial?: string;
}

interface ConfirmOptions {
  /** Botón rojo (acción peligrosa). */
  danger?: boolean;
  /** Texto del botón de aceptar. */
  ok?: string;
}

interface Dialogs {
  prompt(opts: PromptOptions): Promise<string | null>;
  confirm(title: string, message: string, opts?: ConfirmOptions): Promise<boolean>;
  /** Muestra el diálogo de desbloqueo (o creación) de la bóveda. `true` si quedó abierta. */
  unlockVault(reason?: string): Promise<boolean>;
}

const Ctx = createContext<Dialogs | null>(null);

export const useDialogs = () => {
  const d = useContext(Ctx);
  if (!d) throw new Error("DialogsProvider ausente");
  return d;
};

type Active =
  | { kind: "prompt"; opts: PromptOptions; resolve: (v: string | null) => void }
  | { kind: "confirm"; title: string; message: string; opts?: ConfirmOptions; resolve: (v: boolean) => void }
  | { kind: "unlock"; reason?: string; resolve: (v: boolean) => void };

export function DialogsProvider({ children, onVaultChanged }: { children: ReactNode; onVaultChanged: () => void }) {
  const t = useT();
  const [queue, setQueue] = useState<Active[]>([]);
  const pendingUnlock = useRef<Promise<boolean> | null>(null);
  const push = useCallback((a: Active) => setQueue((q) => [...q, a]), []);
  const pop = useCallback(() => setQueue((q) => q.slice(1)), []);

  const api: Dialogs = {
    prompt: (opts) => new Promise((resolve) => push({ kind: "prompt", opts, resolve })),
    confirm: (title, message, opts) => new Promise((resolve) => push({ kind: "confirm", title, message, opts, resolve })),
    unlockVault: (reason) => {
      // Varias pestañas que piden la bóveda a la vez comparten un solo diálogo.
      if (!pendingUnlock.current) {
        pendingUnlock.current = new Promise<boolean>((resolve) =>
          push({ kind: "unlock", reason, resolve: (ok) => { pendingUnlock.current = null; resolve(ok); } }),
        );
      }
      return pendingUnlock.current;
    },
  };

  const active = queue[0];
  return (
    <Ctx.Provider value={api}>
      {children}
      {active?.kind === "prompt" && (
        <PromptDialog opts={active.opts} onDone={(v) => { active.resolve(v); pop(); }} />
      )}
      {active?.kind === "confirm" && (
        <Modal title={active.title} onClose={() => { active.resolve(false); pop(); }}>
          <p className="mb-4 whitespace-pre-line text-sm text-neutral-300">{active.message}</p>
          <div className="flex justify-end gap-2">
            <button className={btn} onClick={() => { active.resolve(false); pop(); }}>{t("common.cancel")}</button>
            <button className={active.opts?.danger ? btnDanger : btnPrimary} autoFocus={!active.opts?.danger}
              onClick={() => { active.resolve(true); pop(); }}>{active.opts?.ok ?? t("common.accept")}</button>
          </div>
        </Modal>
      )}
      {active?.kind === "unlock" && (
        <VaultUnlock reason={active.reason}
          onDone={(ok) => { active.resolve(ok); pop(); if (ok) onVaultChanged(); }} />
      )}
    </Ctx.Provider>
  );
}

function PromptDialog({ opts, onDone }: { opts: PromptOptions; onDone: (v: string | null) => void }) {
  const t = useT();
  const [value, setValue] = useState(opts.initial ?? "");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    onDone(value);
  };
  return (
    <Modal title={opts.title} onClose={() => onDone(null)}>
      <form onSubmit={submit} className="space-y-3">
        <label className="block space-y-1 text-sm">
          <span className="text-neutral-400">{opts.label}</span>
          <input className={input} autoFocus type={opts.secret ? "password" : "text"} value={value}
            onChange={(e) => setValue(e.target.value)} />
        </label>
        <div className="flex justify-end gap-2">
          <button type="button" className={btn} onClick={() => onDone(null)}>{t("common.cancel")}</button>
          <button type="submit" className={btnPrimary}>{t("common.accept")}</button>
        </div>
      </form>
    </Modal>
  );
}
