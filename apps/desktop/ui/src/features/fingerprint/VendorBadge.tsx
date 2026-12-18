// Distintivo de fabricante y modo en la pestaña (fingerprint en vivo) y menú para
// fijar el fabricante a mano (capa 4 forzada).
import { useEffect, useRef } from "react";
import type { Fingerprint } from "../../ipc/session";
import { VENDOR_BADGES, VENDOR_IDS, VENDOR_NAMES } from "../../app/vendors";
import { useT, type Translate } from "../../i18n";

export type Mode = "unknown" | "user" | "privileged" | "config";

export const modeOf = (fp?: Fingerprint): Mode =>
  (["user", "privileged", "config"] as const).find((m) => m === fp?.mode) ?? "unknown";

/** Color de acento de la pestaña según el modo: configuración = rojo, privilegiado = ámbar. */
export const MODE_ACCENT: Record<Mode, string | null> = {
  unknown: null, user: null, privileged: "#f59e0b", config: "#ef4444",
};

/** `Cisco · modo config · R1 · 95% (prompt / MOTD)` en el idioma activo. */
export function fingerprintText(tr: Translate, fp: Fingerprint, forced = false): string {
  const base = tr("terminal.status", {
    vendor: VENDOR_NAMES[fp.vendor] ?? "?",
    mode: tr(`modes.${modeOf(fp)}`),
    host: fp.hostname ? ` · ${fp.hostname}` : "",
    conf: Math.round(fp.confidence * 100),
  });
  const how = forced ? tr("tab.forced")
    : fp.vendorSource ? tr("tab.detected", { source: tr(`tab.sources.${fp.vendorSource}`) }) : "";
  return how ? `${base} (${how})` : base;
}

export function VendorBadge({ fp, forced }: { fp?: Fingerprint; forced?: boolean }) {
  const t = useT();
  const badge = fp ? VENDOR_BADGES[fp.vendor] : undefined;
  const mode = modeOf(fp);
  if (!badge) return null;
  return (
    <span className="flex shrink-0 items-center gap-1" data-testid="vendor-badge" data-vendor={fp?.vendor} data-mode={mode}>
      <span className="rounded-md px-1 text-[10px] font-bold leading-4 text-white"
        style={{ backgroundColor: badge.color }} title={fingerprintText(t, fp!, forced)}>
        {badge.short}{forced ? "*" : ""}
      </span>
      {mode !== "unknown" && (
        <span className={`rounded-md px-1 text-[10px] leading-4 ${mode === "config" ? "bg-red-600 font-bold text-white"
          : mode === "privileged" ? "bg-amber-500/20 text-amber-300" : "bg-ink-800 text-ink-400"}`}>
          {t(`tab.modeShort.${mode}`)}
        </span>
      )}
    </span>
  );
}

interface MenuProps {
  x: number;
  y: number;
  current: string | null;
  onPick: (vendor: string | null) => void;
  onClose: () => void;
}

/** Menú contextual de la pestaña: fabricante automático o fijado a mano. */
export function VendorMenu({ x, y, current, onPick, onClose }: MenuProps) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const close = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) onClose(); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    return () => { window.removeEventListener("mousedown", close); window.removeEventListener("keydown", esc); };
  }, [onClose]);
  const item = (id: string | null, label: string) => (
    <button key={id ?? "auto"} role="menuitemradio" aria-checked={current === id}
      onClick={() => { onPick(id); onClose(); }}
      className="flex w-full items-center gap-2 rounded-md px-2.5 py-1 text-left hover:bg-ink-700/70">
      <span className="w-3 text-brand-400">{current === id ? "•" : ""}</span>
      {id && <span className="h-2 w-2 rounded-full" style={{ backgroundColor: VENDOR_BADGES[id]?.color }} />}
      {label}
    </button>
  );
  return (
    <div ref={ref} role="menu" aria-label={t("tab.vendorMenu")}
      className="fixed z-50 min-w-48 rounded-lg border border-ink-700/80 bg-ink-800/95 p-1 text-sm shadow-xl shadow-black/50 backdrop-blur"
      style={{ left: x, top: y }}>
      <div className="px-3 py-1 text-xs text-ink-500">{t("tab.vendorMenu")}</div>
      {item(null, t("tab.auto"))}
      {VENDOR_IDS.map((v) => item(v, VENDOR_NAMES[v]))}
    </div>
  );
}
