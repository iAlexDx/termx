import { useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { FolderSync, RefreshCw, Settings2, SquareTerminal, Zap } from "lucide-react";
import { btnPrimary, field, input } from "../../components/ui";
import { DEFAULT_SERIAL, profileAdd, type ProfileNode, type Protocol, type SerialSettings, type Settings } from "../../ipc/profiles";
import { asCmdError } from "../../ipc/error";
import { errorText } from "../../i18n/errors";
import { ancestors } from "../profiles/tree";
import type { Auth, Target } from "../../ipc/session";
import { useT } from "../../i18n";
import { shortcutHint } from "../../app/shortcuts";
import { SerialFields } from "../serial/SerialFields";
import { hasCap } from "../../ipc/edition";
import { loggingGet } from "../../ipc/logging";
import { parseCommand, toCommand, commandTitle } from "../newtab/commandLine";
import { Understood, quickTarget, savedRefs } from "../newtab/Understood";
import { rememberCommand, useNewTabSettings } from "../newtab/settings";

interface Props {
  /** Sesiones guardadas: las SSH se ofrecen como bastión. */
  nodes: ProfileNode[];
  /** `keepOpen` (Ctrl+Enter): abrir la pestaña sin salir de esta página. */
  onConnect: (target: Target, title: string, keepOpen?: boolean) => void;
  /** La línea de comando nombró una sesión guardada (o se acaba de guardar en el árbol). */
  onConnectProfile: (id: string, keepOpen?: boolean, password?: string) => void;
  onSettings: () => void;
  /** Se guardó una sesión nueva en el árbol. */
  onSaved?: () => void;
  onOpenLocal?: () => void;
  onTransfers?: () => void;
  /** Lo que ya se había escrito en la barra de comando, al pasar al formulario. */
  initialCommand?: string;
}

const PROTOCOLS: Protocol[] = ["ssh", "telnet", "serial"];
const DEFAULT_PORT: Record<Protocol, number> = { ssh: 22, telnet: 23, serial: 0 };

/** Conexión rápida sin guardar perfil. Para lo habitual, mejor el árbol de sesiones. */
export function ConnectForm({ nodes, onConnect, onConnectProfile, onSettings, onSaved, onOpenLocal, onTransfers, initialCommand }: Props) {
  const t = useT();
  const [settings] = useNewTabSettings();
  const [cmd, setCmd] = useState("");
  const cmdRef = useRef<HTMLInputElement>(null);
  /** El último cambio vino de los campos: la línea de comando se reescribe con su equivalente. */
  const editedForm = useRef(false);
  const [protocol, setProtocol] = useState<Protocol>("ssh");
  const [host, setHost] = useState("");
  const [port, setPort] = useState(22);
  const [user, setUser] = useState("");
  const [authMode, setAuthMode] = useState<"password" | "key" | "agent">("password");
  const useKey = authMode === "key";
  const useAgent = protocol === "ssh" && authMode === "agent";
  const [password, setPassword] = useState("");
  const [keyPath, setKeyPath] = useState("~/.ssh/id_ed25519");
  const [passphrase, setPassphrase] = useState("");
  const [legacy, setLegacy] = useState(false);
  const [log, setLog] = useState(false);
  // Marcado de entrada si el ajuste global registra todas las sesiones.
  const [globalLog, setGlobalLog] = useState(false);
  useEffect(() => { loggingGet().then((c) => { setLog(c.enabled); setGlobalLog(c.enabled); }).catch(() => {}); }, []);
  const [jumpId, setJumpId] = useState("");
  const [serial, setSerial] = useState<SerialSettings>(DEFAULT_SERIAL);
  /** Guardar en el árbol de sesiones al conectar. Sin nombre: se usa la dirección (y luego el hostname). */
  const [save, setSave] = useState(false);
  const [saveName, setSaveName] = useState("");
  const [saveFolder, setSaveFolder] = useState("");
  const [saveError, setSaveError] = useState<string | null>(null);
  const folders = nodes.filter((n) => n.kind === "folder")
    .map((f) => ({ id: f.id, label: [...ancestors(nodes, f.parent).reverse().map((a) => a.name), f.name].join(" / ") }))
    .sort((a, b) => a.label.localeCompare(b.label));

  // Solo sesiones SSH pueden hacer de bastión (el backend lo vuelve a comprobar).
  const bastions = nodes.filter((n) => n.kind === "session" && (n.settings.protocol ?? "ssh") === "ssh");

  const saved = useMemo(() => savedRefs(nodes), [nodes]);
  const caps = { telnet: hasCap("telnet"), serial: hasCap("serial") };
  const parsed = useMemo(() => parseCommand(cmd, saved, caps), [cmd, saved]); // eslint-disable-line react-hooks/exhaustive-deps
  const jumpName = bastions.find((b) => b.id === jumpId)?.name;
  const formCommand = toCommand({
    kind: "quick", protocol, host: host.trim(), port, user: user.trim(),
    keyPath: protocol === "ssh" && useKey ? keyPath : undefined,
    jumpId: jumpId || undefined, jumpName: protocol === "serial" ? undefined : jumpName,
    // Con el log global encendido, `--log` sobra.
    legacy: protocol === "ssh" && legacy, log: log && !globalLog, serial: protocol === "serial" ? serial : undefined,
  });
  // Lo escrito en la barra de comando pasa a los campos al abrir el formulario.
  useEffect(() => { if (initialCommand) typeCommand(initialCommand); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!editedForm.current) return;
    editedForm.current = false;
    setCmd(formCommand);
  }, [formCommand]);

  /** Línea de comando → campos. */
  const typeCommand = (value: string) => {
    setCmd(value);
    const r = parseCommand(value, saved, caps);
    if (!r?.ok || r.command.kind !== "quick") return;
    const c = r.command;
    setProtocol(c.protocol);
    setLog(c.log || globalLog);
    if (c.protocol === "serial") { if (c.serial) setSerial(c.serial); return; }
    setHost(c.host);
    setPort(c.port);
    setUser(c.user);
    // El comando no dice nada del agente: si estaba elegido, se respeta.
    setAuthMode((m) => (c.keyPath ? "key" : m === "agent" ? m : "password"));
    if (c.keyPath) setKeyPath(c.keyPath);
    setJumpId(c.jumpId ?? "");
    setLegacy(c.legacy);
  };

  const runCommand = (keepOpen: boolean) => {
    if (!parsed?.ok) { cmdRef.current?.focus(); return; }
    rememberCommand(cmd);
    const c = parsed.command;
    if (c.kind === "profile") { onConnectProfile(c.id, keepOpen); return; }
    const target = quickTarget(c, globalLog);
    if (target.kind === "quick" && !target.auth && useAgent && c.protocol === "ssh") target.auth = { kind: "agent" };
    // Si además escribió la contraseña en el campo, se usa en vez de preguntarla.
    if (target.kind === "quick" && !target.auth && password && c.protocol !== "serial") {
      target.auth = { kind: "password", password };
    }
    onConnect(target, commandTitle(c), keepOpen);
  };
  const onCmdKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter") return;
    e.preventDefault();
    runCommand(e.ctrlKey || e.metaKey);
  };

  const pick = (p: Protocol) => {
    editedForm.current = true;
    setProtocol(p);
    if (port === DEFAULT_PORT[protocol]) setPort(DEFAULT_PORT[p]);
  };

  /** "Guardar en el árbol": se crea la sesión y se conecta desde ella. */
  const saveAndConnect = async () => {
    const h = host.trim();
    const settings: Settings = protocol === "serial"
      ? { protocol, serial, logging: log ? true : undefined }
      : {
        protocol, host: h, port, username: user.trim() || undefined,
        auth: protocol === "ssh" && useKey ? { kind: "keyFile", path: keyPath, passphraseCredentialId: null }
          : useAgent ? { kind: "agent" } : undefined,
        legacyAlgorithms: protocol === "ssh" && legacy ? true : undefined,
        jump: jumpId || undefined, logging: log && !globalLog ? true : undefined,
      };
    const name = saveName.trim() || (protocol === "serial" ? serial.port : h);
    try {
      const id = await profileAdd(saveFolder || null, "session", name, settings);
      onSaved?.();
      if (formCommand) rememberCommand(formCommand);
      onConnectProfile(id, false, password || undefined);
    } catch (err) {
      setSaveError(errorText(t, asCmdError(err)));
    }
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (save) { void saveAndConnect(); return; }
    const h = host.trim();
    const u = user.trim();
    if (protocol === "serial") {
      if (formCommand) rememberCommand(formCommand);
      onConnect({ kind: "quick", protocol, host: "", port: 0, user: "", legacy: false, log, serial }, serial.port);
      return;
    }
    let auth: Auth | undefined;
    if (formCommand) rememberCommand(formCommand);
    if (protocol === "ssh") {
      // Sin contraseña escrita, se pregunta al conectar (no se guarda en ningún sitio).
      auth = useKey ? { kind: "key", path: keyPath, passphrase: passphrase || undefined }
        : useAgent ? { kind: "agent" }
        : password ? { kind: "password", password } : undefined;
    } else if (password) {
      auth = { kind: "password", password };
    }
    onConnect(
      { kind: "quick", protocol, host: h, port, user: u, auth, legacy, log, jumpId: jumpId || undefined },
      // Puerto en el título solo si no es el de siempre (varias sesiones al mismo host).
      `${u ? `${u}@` : ""}${h}${port && port !== (protocol === "telnet" ? 23 : 22) ? `:${port}` : ""}`,
    );
  };

  return (
    <div className="h-full overflow-auto bg-[radial-gradient(ellipse_80%_60%_at_50%_0%,color-mix(in_srgb,var(--color-brand-900)_35%,transparent),transparent)]">
    <form onSubmit={submit} data-testid="quick-form"
      onInputCapture={(e) => { if (e.target !== cmdRef.current) editedForm.current = true; }}
      className="mx-auto my-14 w-full max-w-md space-y-3.5 rounded-2xl border border-ink-800 bg-ink-900/80 p-6 shadow-2xl shadow-black/40 backdrop-blur">
      <div className="mb-1 flex items-start gap-3">
        <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-brand-500/15 text-brand-300 ring-1 ring-inset ring-brand-400/20">
          <Zap size={20} aria-hidden />
        </span>
        <div className="min-w-0 flex-1 space-y-1">
          <h1 className="text-lg font-semibold tracking-tight text-ink-50">{t("quick.title")}</h1>
          <p className="text-xs leading-relaxed text-ink-400">
            {t("cmdline.hintForm")} {t("quick.hint", { key: shortcutHint("finder") })}
          </p>
        </div>
        <button type="button" onClick={onSettings} title={t("newtab.settingsTitle")} aria-label={t("newtab.settingsTitle")}
          data-testid="newtab-settings"
          className="-mr-1.5 -mt-1 grid h-8 w-8 shrink-0 place-items-center rounded-md text-ink-500 transition-colors hover:bg-ink-800 hover:text-ink-100">
          <Settings2 size={16} aria-hidden />
        </button>
      </div>
      <div>
        <div className="flex items-center gap-2 rounded-xl border border-ink-700 bg-ink-950 pl-3 pr-2 transition focus-within:border-brand-500 focus-within:ring-2 focus-within:ring-brand-500/25">
          <span className="font-mono font-semibold text-brand-300" aria-hidden>›</span>
          <input ref={cmdRef} value={cmd} onChange={(e) => typeCommand(e.target.value)} onKeyDown={onCmdKey}
            aria-label={t("cmdline.label")} placeholder={t("cmdline.placeholder")} data-testid="cmd-input"
            spellCheck={false} autoCapitalize="off" autoCorrect="off" autoComplete="off" autoFocus
            className="min-w-0 flex-1 bg-transparent py-2.5 font-mono text-sm text-ink-50 outline-none placeholder:text-ink-500" />
          <kbd className="rounded border border-ink-700 px-1.5 py-px font-sans text-[10px] text-ink-400">Enter</kbd>
        </div>
        {settings.preview && cmd.trim() !== "" && <Understood result={parsed} agent={useAgent} />}
      </div>
      <div className="flex items-center gap-3 text-xs text-ink-500 before:h-px before:flex-1 before:bg-ink-800 after:h-px after:flex-1 after:bg-ink-800">
        {t("cmdline.orFill")}
      </div>
      <div role="radiogroup" aria-label={t("quick.protocol")} className="flex gap-1 rounded-lg bg-ink-950/70 p-1 text-sm ring-1 ring-inset ring-ink-800">
        {/* Telnet y serie pueden quedar fuera de la edición (editions.json). */}
        {PROTOCOLS.filter((p) => p === "ssh" || hasCap(p)).map((p) => (
          <button key={p} type="button" role="radio" aria-checked={protocol === p} onClick={() => pick(p)}
            className={`flex-1 rounded-md py-1.5 font-medium transition-colors ${protocol === p ? "bg-ink-700/80 text-ink-50 shadow-sm ring-1 ring-inset ring-white/5" : "text-ink-400 hover:text-ink-200"}`}>
            {t(`protocols.${p}`)}
          </button>
        ))}
      </div>

      {protocol === "serial" ? (
        <SerialFields value={serial} onChange={setSerial} required />
      ) : (
        <>
          <div className="flex gap-2">
            <input className={input} placeholder={t("quick.host")} value={host} required
              onChange={(e) => setHost(e.target.value)} />
            <input className={`${field} w-24`} type="number" min={1} max={65535} value={port} aria-label={t("editor.port")}
              onChange={(e) => setPort(Number(e.target.value))} />
          </div>
          <input className={input} placeholder={protocol === "ssh" ? t("quick.user") : t("quick.userOptional")}
            value={user} required={protocol === "ssh"} onChange={(e) => setUser(e.target.value)} />
          {protocol === "ssh" && (
            <label className="flex items-center gap-3 text-sm">
              <span className="shrink-0 text-[13px] font-medium text-ink-300">{t("access.quickAuth")}</span>
              <select className={`${field} w-full`} value={authMode} data-testid="quick-auth"
                onChange={(e) => setAuthMode(e.target.value as typeof authMode)}>
                <option value="password">{t("access.passwordLabel")}</option>
                <option value="key">{t("editor.authKeyFile")}</option>
                <option value="agent">{t("access.authAgent")}</option>
              </select>
            </label>
          )}
          {protocol === "ssh" && useKey ? (
            <>
              <input className={input} placeholder={t("quick.keyPath")} value={keyPath}
                onChange={(e) => setKeyPath(e.target.value)} />
              <input className={input} type="password" placeholder={t("quick.passphrase")}
                value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />
            </>
          ) : !useAgent && (
            <input className={input} type="password" value={password} onChange={(e) => setPassword(e.target.value)}
              placeholder={protocol === "ssh" ? t("quick.password") : t("quick.passwordOptional")} />
          )}
          <label className="block space-y-1 text-sm">
            <span className="text-[13px] font-medium text-ink-300">{t("quick.jump")}</span>
            <select className={`${field} w-full`} value={jumpId} onChange={(e) => setJumpId(e.target.value)}>
              <option value="">{t("quick.jumpNone")}</option>
              {bastions.map((b) => <option key={b.id} value={b.id}>{b.name}{b.settings.host ? ` · ${b.settings.host}` : ""}</option>)}
            </select>
          </label>
          {protocol === "ssh" && (
            <label className="flex items-center gap-2 text-sm text-ink-400">
              <input type="checkbox" checked={legacy} onChange={(e) => setLegacy(e.target.checked)} />
              {t("quick.legacy")}
            </label>
          )}
        </>
      )}
      <label className="flex items-center gap-2 text-sm text-ink-400">
        <input type="checkbox" checked={log} onChange={(e) => setLog(e.target.checked)} />
        {t("quick.log")}
      </label>
      <label className="flex items-center gap-2 text-sm text-ink-300">
        <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} data-testid="quick-save" />
        {t("quick.saveToTree")}
      </label>
      {save && (
        <div className="grid grid-cols-2 gap-2 rounded-lg bg-ink-950/50 p-2.5 ring-1 ring-inset ring-ink-800">
          <label className="space-y-1 text-xs text-ink-400">
            <span>{t("quick.saveName")}</span>
            <input className={input} value={saveName} onChange={(e) => setSaveName(e.target.value)} data-testid="quick-save-name"
              placeholder={protocol === "serial" ? serial.port || "COM1" : host.trim() || t("quick.saveNamePh")} />
          </label>
          <label className="space-y-1 text-xs text-ink-400">
            <span>{t("quick.saveFolder")}</span>
            <select className={`${field} w-full`} value={saveFolder} onChange={(e) => setSaveFolder(e.target.value)}>
              <option value="">{t("quick.saveRoot")}</option>
              {folders.map((f) => <option key={f.id} value={f.id}>{f.label}</option>)}
            </select>
          </label>
          <p className="col-span-2 text-[11px] leading-relaxed text-ink-500">{t("quick.saveHint")}</p>
          {saveError && <p className="col-span-2 text-xs text-red-400">{saveError}</p>}
        </div>
      )}
      <button type="submit" className={`${btnPrimary} w-full py-2`}>
        {save ? t("quick.saveConnect") : t("quick.connect")}
      </button>
      {(onOpenLocal || onTransfers) && (
        <div className="flex items-center justify-center gap-2 pt-1 text-xs text-ink-500">
          <span>{t("quick.or")}</span>
          {onOpenLocal && (
            <button type="button" onClick={onOpenLocal} data-testid="form-open-local"
              className="inline-flex items-center gap-1.5 rounded-md px-2 py-1 text-ink-300 transition-colors hover:bg-ink-800 hover:text-ink-100">
              <SquareTerminal size={13} aria-hidden />{t("actions.openLocal")}</button>
          )}
          {onTransfers && hasCap("sftp") && (
            <button type="button" onClick={onTransfers}
              className="inline-flex items-center gap-1.5 rounded-md px-2 py-1 text-ink-300 transition-colors hover:bg-ink-800 hover:text-ink-100">
              <FolderSync size={13} aria-hidden />{t("ui.transfers")}</button>
          )}
        </div>
      )}
      {formCommand && (
        <p className="flex items-start gap-1.5 text-xs text-ink-500" data-testid="cmd-equivalent">
          <RefreshCw size={12} className="mt-0.5 shrink-0" aria-hidden />
          <span>
            {t("cmdline.equivalent")} <code className="break-all font-mono text-ink-300">{formCommand}</code>
            {protocol === "ssh" && authMode === "password" ? ` · ${t("cmdline.noPasswordInCommand")}` : ""}
          </span>
        </p>
      )}
    </form>
    </div>
  );
}
