/** Marca de TermX: cuadro con degradado de la marca y el símbolo de terminal. */
export function Logo({ size = 24 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 32 32" aria-hidden className="shrink-0">
      <defs>
        <linearGradient id="termx-logo" x1="0" y1="0" x2="32" y2="32" gradientUnits="userSpaceOnUse">
          <stop offset="0" style={{ stopColor: "var(--color-brand-400)" }} />
          <stop offset="1" style={{ stopColor: "var(--color-brand-700)" }} />
        </linearGradient>
      </defs>
      <rect width="32" height="32" rx="8" fill="url(#termx-logo)" />
      <rect x="0.5" y="0.5" width="31" height="31" rx="7.5" fill="none" stroke="#fff" strokeOpacity="0.18" />
      <path d="M9 11l5 5-5 5" fill="none" stroke="#fff" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M16.5 21.5h7" stroke="#fff" strokeOpacity="0.85" strokeWidth="2.6" strokeLinecap="round" />
    </svg>
  );
}
