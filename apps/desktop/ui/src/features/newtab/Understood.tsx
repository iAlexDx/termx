import { AlertTriangle, CheckCircle2, Info, XCircle } from "lucide-react";
import { useT, type MessageKey } from "../../i18n";
import type { Target } from "../../ipc/session";
import { commandTitle, type Note, type ParseResult, type ParsedCommand, type QuickCommand, type SavedRef } from "./commandLine";
import type { ProfileNode } from "../../ipc/profiles";

/** Sesiones guardadas que la línea de comando puede nombrar. */
export const savedRefs = (nodes: ProfileNode[]): SavedRef[] =>
  nodes.filter((n) => n.kind === "session").map((n) => ({
    id: n.id, name: n.name, host: n.settings.host, protocol: n.settings.protocol,
  }));

/** Conexión rápida a partir de un comando: sin llave, la contraseña se pregunta al conectar. */
export const quickTarget = (c: QuickCommand, globalLog = false): Target => ({
  kind: "quick",
  protocol: c.protocol,
  host: c.host,
  port: c.port,
  user: c.user,
  auth: c.keyPath ? { kind: "key", path: c.keyPath } : undefined,
  legacy: c.legacy,
  log: c.log || globalLog,
  jumpId: c.jumpId,
  serial: c.serial,
});

const Chip = ({ label, value, brand }: { label?: string; value: string; brand?: boolean }) => (
  <span className={`inline-flex items-baseline gap-1.5 rounded-md px-2 py-0.5 text-xs ${brand ? "bg-brand-500/15 text-brand-200" : "bg-ink-800 text-ink-100"}`}>
    {label && <span className="text-ink-400">{label}</span>}
    {value}
  </span>
);

function Chips({ c, agent }: { c: ParsedCommand; agent?: boolean }) {
  const t = useT();
  if (c.kind === "profile") return <Chip brand label={t("cmdline.chipSaved")} value={c.name} />;
  if (c.protocol === "serial" && c.serial) {
    const s = c.serial;
    return (
      <>
        <Chip brand value={t("protocols.serial")} />
        <Chip label={t("cmdline.chipSerialPort")} value={s.port} />
        <Chip label={t("cmdline.chipBaud")} value={String(s.baudRate)} />
        <Chip label={t("cmdline.chipFrame")} value={`${s.dataBits}${s.parity[0].toUpperCase()}${s.stopBits}`} />
        {c.log && <Chip value={t("cmdline.log")} />}
      </>
    );
  }
  return (
    <>
      <Chip brand value={t(`protocols.${c.protocol}`)} />
      {c.user && <Chip label={t("cmdline.chipUser")} value={c.user} />}
      <Chip label={t("cmdline.chipHost")} value={c.host} />
      <Chip label={t("cmdline.chipPort")} value={String(c.port)} />
      {c.protocol === "ssh" && (
        <Chip label={t("cmdline.chipAuth")} value={
          c.keyPath ? t("cmdline.authKey", { path: c.keyPath }) : t(agent ? "access.authAgent" : "cmdline.authAsk")
        } />
      )}
      {c.jumpName && <Chip label={t("cmdline.chipJump")} value={c.jumpName} />}
      {c.legacy && <Chip value={t("cmdline.legacy")} />}
      {c.log && <Chip value={t("cmdline.log")} />}
    </>
  );
}

const noteText = (t: ReturnType<typeof useT>, n: Note | { key: string; vars?: Record<string, string | number> }, kind: "n" | "e") =>
  t(`cmdline.${kind}.${n.key}` as MessageKey, n.vars);

/** "Entendí esto": lo que TermX va a hacer con la línea, antes de conectar. */
export function Understood({ result, compact, agent }: {
  result: ParseResult | null;
  compact?: boolean;
  /** En el formulario se eligió entrar con el agente SSH. */
  agent?: boolean;
}) {
  const t = useT();
  const box = "mt-2.5 rounded-xl bg-ink-950/55 px-3 py-2.5 text-[13px] ring-1 ring-inset ring-ink-800";
  if (!result) {
    return (
      <div className={box} data-testid="cmd-understood">
        <p className="flex items-center gap-2 text-ink-400"><Info size={15} aria-hidden />{t("cmdline.empty")}</p>
      </div>
    );
  }
  if (!result.ok) {
    return (
      <div className={box} data-testid="cmd-understood" data-state="error">
        <p className="flex items-start gap-2 text-red-300"><XCircle size={15} className="mt-0.5 shrink-0" aria-hidden />{noteText(t, result.error, "e")}</p>
      </div>
    );
  }
  const warn = result.notes.some((n) => n.level === "warn");
  return (
    <div className={box} data-testid="cmd-understood" data-state={warn ? "warn" : "ok"}>
      <p className={`flex flex-wrap items-center gap-x-2 gap-y-0.5 font-medium ${warn ? "text-amber-300" : "text-emerald-400"}`}>
        {warn ? <AlertTriangle size={15} aria-hidden /> : <CheckCircle2 size={15} aria-hidden />}
        {warn ? t("cmdline.understoodWarn") : t("cmdline.understood")}
      </p>
      <div className="mt-2 flex flex-wrap gap-1.5"><Chips c={result.command} agent={agent} /></div>
      {!compact && result.notes.length > 0 && (
        <ul className="mt-2 space-y-0.5 text-xs">
          {result.notes.map((n, i) => (
            <li key={i} className={`flex items-start gap-1.5 ${n.level === "warn" ? "text-amber-300" : "text-ink-400"}`}>
              {n.level === "warn" ? <AlertTriangle size={13} className="mt-0.5 shrink-0" aria-hidden /> : <Info size={13} className="mt-0.5 shrink-0" aria-hidden />}
              {noteText(t, n, "n")}
            </li>
          ))}
        </ul>
      )}
      <p className="mt-2 text-[11px] text-ink-500">{t("cmdline.enterHint")}</p>
    </div>
  );
}

/** Texto de una línea para el aviso de la terminal local. */
export function describeForLocal(t: ReturnType<typeof useT>, r: ParseResult): { text: string; error?: boolean } {
  if (!r.ok) return { text: noteText(t, r.error, "e"), error: true };
  const c = r.command;
  const what = c.kind === "profile" ? c.name : `${t(`protocols.${c.protocol}`)} · ${commandTitle(c)}`;
  const warn = r.notes.find((n) => n.level === "warn");
  return { text: `${t("newtab.localInterceptedTitle")}: ${what}${warn ? ` (${noteText(t, warn, "n")})` : ""} — ${t("newtab.localIntercepted")}` };
}
