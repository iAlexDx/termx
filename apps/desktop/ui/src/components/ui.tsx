import { useEffect, type ReactNode } from "react";
import { useT } from "../i18n";

export const field =
  "rounded bg-neutral-900 border border-neutral-700 px-2 py-1.5 text-sm outline-none focus:border-sky-500 placeholder:text-neutral-500";
export const input = `${field} w-full`;
export const btn =
  "rounded px-3 py-1.5 text-sm font-medium disabled:opacity-50 bg-neutral-800 hover:bg-neutral-700";
export const btnPrimary =
  "rounded px-3 py-1.5 text-sm font-medium disabled:opacity-50 bg-sky-600 hover:bg-sky-500";
export const btnDanger =
  "rounded px-3 py-1.5 text-sm font-medium disabled:opacity-50 bg-red-700 hover:bg-red-600";

interface ModalProps {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
}

/** Diálogo modal. Escape lo cierra. */
export function Modal({ title, onClose, children, wide }: ModalProps) {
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
    <div className="fixed inset-0 z-40 flex items-start justify-center bg-black/60 pt-20"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div role="dialog" aria-label={title}
        className={`max-h-[80vh] overflow-auto rounded-lg border border-neutral-700 bg-neutral-900 p-4 shadow-2xl ${wide ? "w-[44rem]" : "w-[26rem]"}`}>
        <div className="mb-3 flex items-center justify-between">
          <h2 className="text-base font-semibold">{title}</h2>
          <button onClick={onClose} aria-label={t("common.close")} className="text-neutral-500 hover:text-neutral-200">×</button>
        </div>
        {children}
      </div>
    </div>
  );
}

export function Label({ text, children, hint }: { text: string; children: ReactNode; hint?: string }) {
  return (
    <label className="block space-y-1 text-sm">
      <span className="text-neutral-400">{text}</span>
      {children}
      {hint && <span className="block text-xs text-neutral-500">{hint}</span>}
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
