import { createContext, useContext, useEffect, type ReactNode } from "react";
import { X } from "lucide-react";
import { useT } from "../i18n";

const btnBase =
  "inline-flex items-center justify-center gap-1.5 rounded-md px-3 py-1.5 text-sm font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-brand-400/60 disabled:pointer-events-none disabled:opacity-50";

export const field =
  "rounded-md bg-ink-950/60 border border-ink-700/80 px-2.5 py-1.5 text-sm text-ink-100 outline-none transition-colors hover:border-ink-600 focus:border-brand-500 focus:ring-2 focus:ring-brand-500/25 placeholder:text-ink-500";
export const input = `${field} w-full`;
export const btn = `${btnBase} bg-ink-800 text-ink-100 ring-1 ring-inset ring-white/5 hover:bg-ink-700`;
export const btnPrimary = `${btnBase} bg-brand-600 text-white shadow-sm shadow-brand-950/50 ring-1 ring-inset ring-white/10 hover:bg-brand-500`;
export const btnDanger = `${btnBase} bg-red-600/90 text-white ring-1 ring-inset ring-white/10 hover:bg-red-500`;

interface ModalProps {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
}

/**
 * Dentro de la ventana de Ajustes, los paneles de configuración (logs, bóveda, IA, licencia…)
 * se muestran como una sección más: su `Modal` pinta solo el contenido. Los diálogos que esos
 * paneles abran por dentro vuelven a ser ventanas normales.
 */
const EmbeddedCtx = createContext(false);
export function Embedded({ children }: { children: ReactNode }) {
  return <EmbeddedCtx.Provider value>{children}</EmbeddedCtx.Provider>;
}

/** Diálogo modal. Escape lo cierra. */
export function Modal(props: ModalProps) {
  return useContext(EmbeddedCtx)
    ? <EmbeddedCtx.Provider value={false}><div data-embedded-panel={props.title}>{props.children}</div></EmbeddedCtx.Provider>
    : <ModalWindow {...props} />;
}

function ModalWindow({ title, onClose, children, wide }: ModalProps) {
  const t = useT();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-40 flex items-start justify-center bg-ink-950/70 pt-20 backdrop-blur-sm"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div role="dialog" aria-label={title}
        className={`max-h-[80vh] overflow-auto rounded-xl border border-ink-700/70 bg-ink-900 p-5 shadow-2xl shadow-black/60 ring-1 ring-white/[0.03] ${wide ? "w-[44rem]" : "w-[26rem]"}`}>
        <div className="-mx-5 -mt-1 mb-4 flex items-center justify-between border-b border-ink-800 px-5 pb-3">
          <h2 className="text-[15px] font-semibold tracking-tight text-ink-50">{title}</h2>
          <button onClick={onClose} aria-label={t("common.close")}
            className="-mr-1.5 grid h-7 w-7 place-items-center rounded-md text-ink-500 transition-colors hover:bg-ink-800 hover:text-ink-100">
            <X size={16} aria-hidden />
          </button>
        </div>
        {children}
      </div>
    </div>
  );
}

export function Label({ text, children, hint }: { text: string; children: ReactNode; hint?: string }) {
  return (
    <label className="block space-y-1 text-sm">
      <span className="text-[13px] font-medium text-ink-300">{text}</span>
      {children}
      {hint && <span className="block text-xs text-ink-500">{hint}</span>}
    </label>
  );
}

/** 1536 → "1.5 KiB". */
export function formatBytes(n: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return i === 0 ? `${v} B` : `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}
