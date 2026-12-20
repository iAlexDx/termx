import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { profileResolve, profilesList, type ProfileNode } from "../ipc/profiles";
import { asCmdError } from "../ipc/error";
import type { Target } from "../ipc/session";
import { vaultStatus } from "../ipc/vault";
import { DialogsProvider } from "../features/dialogs/Dialogs";
import { HostKeyDialog } from "../features/hostkey/HostKeyDialog";
import { CommandPalette, type PaletteAction } from "../features/palette/CommandPalette";
import { ProfileEditor } from "../features/profiles/ProfileEditor";
import { SessionTree, type EditRequest } from "../features/profiles/SessionTree";
import { ConnectForm } from "../features/sessions/ConnectForm";
import { CommandLauncher } from "../features/newtab/CommandLauncher";
import { NewTabSettings } from "../features/newtab/NewTabSettings";
import { localShells, rememberCommand, useNewTabSettings } from "../features/newtab/settings";
import { INTERCEPTED, commandTitle, parseCommand } from "../features/newtab/commandLine";
import { describeForLocal, quickTarget, savedRefs } from "../features/newtab/Understood";
import { TerminalPane, type PaneState } from "../features/terminal/TerminalPane";
import { VaultPanel } from "../features/vault/VaultPanel";
import { SftpPanel } from "../features/sftp/SftpPanel";
import { TunnelsPanel } from "../features/tunnels/TunnelsPanel";
import { SnippetBar, SnippetEditor } from "../features/snippets/SnippetBar";
import { appliesTo, payload, snippetsList, type Snippet } from "../ipc/snippets";
import { matchShortcut, shortcutHint, type Shortcut } from "./shortcuts";
import { LANGUAGES, useI18n, type Lang, type Translate } from "../i18n";
import { errorText } from "../i18n/errors";
import { VENDOR_IDS, VENDOR_NAMES } from "./vendors";
import { orderedWriter, sessionSetVendor, writeSession, type OpenedSession } from "../ipc/session";
import { multiExecSend } from "../ipc/multiexec";
import { MODE_ACCENT, VendorBadge, VendorMenu, fingerprintText, modeOf } from "../features/fingerprint/VendorBadge";
import { HighlightPanel } from "../features/highlight/HighlightPanel";
import { LogSettingsPanel } from "../features/logging/LogSettingsPanel";
import { MultiExecBar, type MultiExecSession } from "../features/multiexec/MultiExecBar";
import type { AiStatus } from "../ipc/ai";
import { allows, licenseStatus, type LicenseStatus } from "../ipc/license";
import { updateCheck, updateStatus, type UpdateInfo } from "../ipc/updates";
import { LicensePanel, TIER_STYLE } from "../features/license/LicensePanel";
import { ScriptsPanel } from "../features/scripts/ScriptsPanel";
import { edition, hasCap, type Capability } from "../ipc/edition";
import { ArrowLeftRight, FileCode2, FileText, FolderOpen, Highlighter, Languages, Layers, Lock, LockOpen, Palette, Plus, Search, Sparkles, X } from "lucide-react";
import { Logo } from "../components/Logo";
import { ThemeMenu } from "../features/theme/ThemeMenu";
import { useTheme } from "../features/theme/ThemeProvider";
import { THEME_IDS } from "../features/theme/themes";

// IA local opcional: chunks diferidos. Con la IA apagada no se descargan ni se ejecutan.
const AiSettingsPanel = lazy(() => import("../features/ai/AiSettingsPanel"));
const CopilotPanel = lazy(() => import("../features/ai/CopilotPanel"));


/** Barra de estado: banner, huella de la llave del host, bastiones, túneles y log. */
function openedText(tr: Translate, o: OpenedSession, tunnels = o.tunnels.length): string {
  const log = o.logPath ? tr("terminal.logInfo", { path: o.logPath }) : "";
  const head = o.hostFingerprint ? tr("terminal.hostKeyInfo", { banner: o.banner, fp: o.hostFingerprint }) : o.banner;
  const jumps = o.jumps > 0 ? tr("terminal.viaJumps", { n: o.jumps }) : "";
  const tun = tunnels > 0 ? tr("terminal.tunnelsOpen", { n: tunnels }) : "";
  return head + jumps + tun + log;
}


interface Pane extends PaneState {
  key: number;
  target: Target;
  name: string;
  color?: string | null;
  autoReconnect: boolean;
  /** Cambiarlo vuelve a montar el panel = reconexión limpia con terminal nuevo. */
  epoch: number;
  /** Túneles abiertos ahora (cambia desde el panel de túneles). */
  tunnelCount?: number;
  /** Fabricante fijado a mano desde la pestaña (`null`/ausente = automático). */
  forcedVendor?: string | null;
}

interface Tab {
  key: number;
  panes: Pane[];
  dir: "row" | "col";
  focus: number;
}

const MAX_PANES = 4;

/** Botón de la barra de estado; `on` = panel abierto. */
const statusBtn = (on: boolean) =>
  `flex items-center gap-1.5 rounded-md px-2 py-1 transition-colors ${on ? "bg-brand-500/15 text-brand-300" : "hover:bg-ink-800 hover:text-ink-100"}`;
let nextKey = 1;

export function App() {
  const { t: tr, lang, setLang } = useI18n();
  const { theme, setTheme } = useTheme();
  const [themeMenu, setThemeMenu] = useState(false);
  const [nodes, setNodes] = useState<ProfileNode[]>([]);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState<number | null>(null);
  const [editing, setEditing] = useState<EditRequest | null>(null);
  const [vaultOpen, setVaultOpen] = useState(false);
  const [palette, setPalette] = useState(false);
  const [unlocked, setUnlocked] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [sftpOpen, setSftpOpen] = useState(false);
  const [tunnelsOpen, setTunnelsOpen] = useState(false);
  const [snippets, setSnippets] = useState<Snippet[]>([]);
  /** `undefined` = editor cerrado; `null` = snippet nuevo. */
  const [editingSnippet, setEditingSnippet] = useState<Snippet | null | undefined>(undefined);
  const [highlightOpen, setHighlightOpen] = useState(false);
  const [logsOpen, setLogsOpen] = useState(false);
  const [multiOpen, setMultiOpen] = useState(false);
  /** Destinos de Multi-Exec por clave de panel. */
  const [multiTargets, setMultiTargets] = useState<number[]>([]);
  const [mirror, setMirror] = useState(false);
  const [vendorMenu, setVendorMenu] = useState<{ x: number; y: number; tabKey: number; paneKey: number } | null>(null);
  const [ai, setAi] = useState<AiStatus | null>(null);
  const [aiSettingsOpen, setAiSettingsOpen] = useState(false);
  const [copilotOpen, setCopilotOpen] = useState(false);
  /** Se incrementa para pedir al copiloto "explicar el último error" (0 = nada pendiente). */
  const [explainReq, setExplainReq] = useState(0);
  const [license, setLicense] = useState<LicenseStatus | null>(null);
  const [licenseOpen, setLicenseOpen] = useState(false);
  const [scriptsOpen, setScriptsOpen] = useState(false);
  /** Actualización encontrada (al arrancar o a mano) y aún no instalada. */
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [newTab] = useNewTabSettings();
  const [newTabSettingsOpen, setNewTabSettingsOpen] = useState(false);
  /** Página de pestaña nueva: el formulario aunque el modo sea otro (paleta, "Abrir el formulario"). */
  const [showForm, setShowForm] = useState<{ command: string } | null>(null);

  // Portable pedido pero la carpeta no admite escritura: se avisa una vez al arrancar.
  useEffect(() => {
    const e = edition();
    if (e?.portableError) setNotice(tr("edition.portableFailed", { dir: e.dir }));
  }, []);

  // Un aviso ya mostrado quedaría en el idioma anterior.
  useEffect(() => setNotice(null), [lang]);

  const refreshNodes = useCallback(() => { profilesList().then(setNodes).catch(() => {}); }, []);
  const refreshVault = useCallback(() => { vaultStatus().then((s) => setUnlocked(s.unlocked)).catch(() => {}); }, []);
  useEffect(() => { refreshNodes(); refreshVault(); snippetsList().then(setSnippets).catch(() => {}); }, [refreshNodes, refreshVault]);

  // Estado de la IA: una sola consulta barata. Solo si el usuario la dejó encendida se
  // vuelve a mirar mientras arranca (Rust la enciende en segundo plano).
  useEffect(() => {
    let tries = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const check = () => invoke<AiStatus>("ai_status").then((s) => {
      setAi(s);
      if (s.starting && ++tries < 20) timer = setTimeout(check, 500);
    }).catch(() => {});
    void check();
    return () => clearTimeout(timer);
  }, []);
  // Licencia (local) y, si el usuario no lo apagó, una consulta de actualizaciones al arrancar.
  useEffect(() => {
    licenseStatus().then(setLicense).catch(() => {});
    updateStatus().then((u) => {
      if (u.configured && u.checkOnStart) updateCheck().then(setUpdate).catch(() => {});
    }).catch(() => {});
  }, []);
  const canMultiExec = allows(license, "multiExec");

  const onAiStatus = (s: AiStatus) => { setAi(s); if (!s.enabled) { setCopilotOpen(false); setExplainReq(0); } };
  const toggleCopilot = () => {
    if (ai?.enabled) setCopilotOpen((o) => !o);
    else setAiSettingsOpen(true);
  };
  const explainError = () => { setCopilotOpen(true); setExplainReq((n) => n + 1); };

  const updatePane = useCallback((tabKey: number, paneKey: number, patch: Partial<Pane>) =>
    setTabs((ts) => ts.map((t) => t.key !== tabKey ? t
      : { ...t, panes: t.panes.map((p) => (p.key === paneKey ? { ...p, ...patch } : p)) })), []);

  const newPane = (target: Target, name: string, autoReconnect = false, color?: string | null): Pane =>
    ({ key: nextKey++, target, name, autoReconnect, color, epoch: 0, connecting: true });

  /** `activate = false` (Ctrl+Enter en la línea de comando): se abre detrás. */
  const openTab = (pane: Pane, activate = true) => {
    const key = nextKey++;
    setTabs((ts) => [...ts, { key, panes: [pane], dir: "row", focus: pane.key }]);
    if (activate) setActive(key);
  };

  const connectProfile = async (id: string, keepOpen = false) => {
    try {
      const r = await profileResolve(id);
      openTab(newPane({ kind: "profile", id }, r.name, r.autoReconnect, r.color), !keepOpen);
      refreshVault();
    } catch (e) {
      setNotice(errorText(tr, asCmdError(e)));
    }
  };

  /** Terminal local con la shell elegida en Ajustes de la pestaña nueva. */
  const openLocal = async () => {
    const shells = await localShells();
    const shell = newTab.localShell || undefined;
    const name = shells.find((s) => s.id === shell)?.name ?? shells[0]?.name ?? tr("newtab.mode.local");
    openTab(newPane({ kind: "local", shell }, name));
  };
  /** Botón + y Ctrl+Shift+T: lo que diga el ajuste "Al abrir una pestaña nueva". */
  const openNewTab = () => {
    setShowForm(null);
    if (newTab.mode === "local") void openLocal();
    else setActive(null);
  };
  const showQuickForm = (command = "") => { setShowForm({ command }); setActive(null); };

  // ssh/telnet/serial/open escritos en la terminal local se abren en una pestaña de TermX.
  const saved = useMemo(() => savedRefs(nodes), [nodes]);
  const caps = { telnet: hasCap("telnet"), serial: hasCap("serial") };
  const parseLocal = (line: string) => {
    const word = line.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
    return INTERCEPTED.includes(word) || line.trim().startsWith("/S ") ? parseCommand(line, saved, caps) : null;
  };
  const localIntercept = {
    describe: (line: string) => {
      const r = parseLocal(line);
      // Mientras solo está la primera palabra (`ssh`), aún no hay nada que corregir.
      if (!r || (!r.ok && line.trim().split(/\s+/).length < 2)) return null;
      return describeForLocal(tr, r);
    },
    open: (line: string) => {
      const r = parseLocal(line);
      if (!r?.ok) return false;
      rememberCommand(line.trim());
      const c = r.command;
      if (c.kind === "profile") void connectProfile(c.id);
      else openTab(newPane(quickTarget(c), commandTitle(c)));
      return true;
    },
  };

  const activeTab = tabs.find((t) => t.key === active) ?? null;
  const focusedPane = activeTab?.panes.find((p) => p.key === activeTab.focus) ?? null;
  // Sesión conectada del panel enfocado (SFTP, túneles y snippets actúan sobre ella).
  const live = focusedPane?.opened && !focusedPane.closed && !focusedPane.connecting ? focusedPane.opened : null;
  const sshId = live?.protocol === "ssh" ? live.id : null;
  const liveNotSsh = !!live && live.protocol !== "ssh";
  const vendor = live ? focusedPane?.fingerprint?.vendor : undefined;
  const sendSnippet = (s: Snippet) => {
    if (!live) { setNotice(tr("snippets.noSession")); return; }
    void writeSession(live.id, payload(s));
  };
  const paneStatus = (p: Pane | null) => {
    if (p?.closed) return p.closed;
    if (!p?.opened) return tr("app.noActiveSession");
    const conn = openedText(tr, p.opened, p.tunnelCount ?? p.opened.tunnels.length);
    return p.fingerprint ? `${fingerprintText(tr, p.fingerprint, !!p.forcedVendor)} · ${conn}` : conn;
  };

  // Sesiones conectadas de todas las pestañas (Multi-Exec).
  const liveSessions: MultiExecSession[] = tabs.flatMap((t) => t.panes)
    .filter((p) => p.opened && !p.closed && !p.connecting)
    .map((p) => ({
      key: p.key, sessionId: p.opened!.id, name: p.fingerprint?.hostname ?? p.name,
      fingerprint: p.fingerprint, forced: !!p.forcedVendor,
    }));
  const mirrorIds = mirror && multiOpen && allows(license, "multiExec")
    ? liveSessions.filter((s) => multiTargets.includes(s.key)).map((s) => s.sessionId) : [];
  const mirrorTo = useRef(mirrorIds);
  mirrorTo.current = mirrorIds;
  const mirrorWrite = useMemo(() => orderedWriter((data) => multiExecSend(mirrorTo.current, data)), []);

  const setVendor = (tabKey: number, paneKey: number, vendor: string | null) => {
    const pane = tabs.find((t) => t.key === tabKey)?.panes.find((p) => p.key === paneKey);
    if (!pane?.opened || pane.closed) return;
    updatePane(tabKey, paneKey, { forcedVendor: vendor });
    sessionSetVendor(pane.opened.id, vendor).catch((e) => setNotice(errorText(tr, asCmdError(e))));
  };

  const closePane = (tabKey: number, paneKey: number) => {
    setTabs((ts) => {
      const out: Tab[] = [];
      for (const t of ts) {
        if (t.key !== tabKey) { out.push(t); continue; }
        const panes = t.panes.filter((p) => p.key !== paneKey);
        if (panes.length) out.push({ ...t, panes, focus: panes.some((p) => p.key === t.focus) ? t.focus : panes[0].key });
      }
      if (!out.some((t) => t.key === active)) setActive(out.length ? out[out.length - 1].key : null);
      return out;
    });
  };

  const closeTab = (tabKey: number) => {
    setTabs((ts) => {
      const out = ts.filter((t) => t.key !== tabKey);
      if (active === tabKey) setActive(out.length ? out[out.length - 1].key : null);
      return out;
    });
  };

  const split = (dir: "row" | "col") => {
    if (!activeTab || !focusedPane || activeTab.panes.length >= MAX_PANES) return;
    const pane = newPane(focusedPane.target, focusedPane.name, focusedPane.autoReconnect, focusedPane.color);
    setTabs((ts) => ts.map((t) => t.key !== activeTab.key ? t
      : { ...t, dir: t.panes.length === 1 ? dir : t.dir, panes: [...t.panes, pane], focus: pane.key }));
  };

  const run = (s: Shortcut) => {
    switch (s) {
      case "palette": setPalette(true); break;
      case "newTab": openNewTab(); break;
      case "closePane": if (activeTab && focusedPane) closePane(activeTab.key, focusedPane.key); break;
      case "splitRight": split("row"); break;
      case "splitDown": split("col"); break;
      case "multiExec": if (hasCap("multiExec")) setMultiOpen((o) => !o); break;
      case "copilot": toggleCopilot(); break;
      case "reconnect":
        if (activeTab && focusedPane) updatePane(activeTab.key, focusedPane.key, { epoch: focusedPane.epoch + 1, closed: undefined });
        break;
      case "nextTab":
      case "prevTab": {
        if (!tabs.length) break;
        const i = tabs.findIndex((t) => t.key === active);
        const n = s === "nextTab" ? (i + 1) % tabs.length : (i - 1 + tabs.length) % tabs.length;
        setActive(tabs[n].key);
        break;
      }
    }
  };
  const runRef = useRef(run);
  runRef.current = run;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const inTerminal = (e.target as HTMLElement | null)?.closest?.(".xterm") != null;
      const s = matchShortcut(e, inTerminal);
      if (!s) return;
      e.preventDefault();
      e.stopPropagation();
      runRef.current(s);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Acciones de la paleta que dependen de una función que la edición puede dejar fuera.
  const ACTION_CAP: Record<string, Capability> = {
    sftp: "sftp", tunnels: "tunnels", multiExec: "multiExec", aiSettings: "ai", scripts: "scripting",
  };
  const allActions: PaletteAction[] = [
    { id: "quick", label: tr("actions.quick"), run: () => showQuickForm() },
    { id: "openLocal", label: tr("actions.openLocal"), run: () => void openLocal() },
    { id: "newTabSettings", label: tr("actions.newTabSettings"), run: () => setNewTabSettingsOpen(true) },
    { id: "newSession", label: tr("actions.newSaved"), run: () => setEditing({ mode: "new", kind: "session", parent: null }) },
    { id: "newFolder", label: tr("actions.newFolder"), run: () => setEditing({ mode: "new", kind: "folder", parent: null }) },
    { id: "vault", label: tr("actions.vault"), run: () => setVaultOpen(true) },
    { id: "sftp", label: tr("actions.sftp"), run: () => setSftpOpen((o) => !o) },
    { id: "tunnels", label: tr("actions.tunnels"), run: () => setTunnelsOpen(true) },
    { id: "snippets", label: tr("actions.snippets"), run: () => setEditingSnippet(null) },
    { id: "highlight", label: tr("actions.highlight"), run: () => setHighlightOpen(true) },
    { id: "logs", label: tr("actions.logs"), run: () => setLogsOpen(true) },
    { id: "multiExec", label: tr("actions.multiExec"), hint: shortcutHint("multiExec"), run: () => setMultiOpen((o) => !o) },
    { id: "aiSettings", label: tr("actions.aiSettings"), run: () => setAiSettingsOpen(true) },
    { id: "scripts", label: tr("actions.scripts"), run: () => setScriptsOpen((o) => !o) },
    { id: "license", label: tr("actions.license"), run: () => setLicenseOpen(true) },
    ...(ai?.enabled ? [
      { id: "copilot", label: tr("actions.copilot"), hint: shortcutHint("copilot"), run: () => setCopilotOpen(true) },
      ...(live ? [{ id: "explainError", label: tr("actions.explainError"), run: explainError }] : []),
    ] : []),
    ...(live && activeTab && focusedPane ? [null, ...VENDOR_IDS].map((v) => ({
      id: `vendor-${v ?? "auto"}`,
      label: tr("actions.vendorOf", { name: v ? VENDOR_NAMES[v] : tr("tab.auto") }),
      run: () => setVendor(activeTab.key, focusedPane.key, v),
    })) : []),
    ...(live ? snippets.filter((s) => appliesTo(s, vendor)).map((s) => (
      { id: `snippet-${s.id}`, label: tr("actions.snippet", { name: s.name }), run: () => sendSnippet(s) })) : []),
    ...(focusedPane ? [
      { id: "splitR", label: tr("actions.splitRight"), hint: shortcutHint("splitRight"), run: () => split("row") },
      { id: "splitD", label: tr("actions.splitDown"), hint: shortcutHint("splitDown"), run: () => split("col") },
      { id: "reconnect", label: tr("actions.reconnect"), hint: shortcutHint("reconnect"), run: () => run("reconnect") },
      { id: "closePane", label: tr("actions.closePane"), hint: shortcutHint("closePane"), run: () => run("closePane") },
    ] : []),
    ...THEME_IDS.filter((id) => id !== theme).map((id) => (
      { id: `theme-${id}`, label: tr("actions.theme", { name: tr(`theme.${id}`) }), run: () => setTheme(id) })),
    ...(Object.keys(LANGUAGES) as Lang[]).filter((l) => l !== lang).map((l) => (
      { id: `lang-${l}`, label: tr("actions.language", { name: LANGUAGES[l] }), run: () => setLang(l) })),
  ];
  const actions = allActions.filter((a) => !ACTION_CAP[a.id] || hasCap(ACTION_CAP[a.id]));

  const tabTitle = (t: Tab) => {
    const p = t.panes.find((x) => x.key === t.focus) ?? t.panes[0];
    return p.fingerprint?.hostname && p.fingerprint.hostname !== p.name ? `${p.name} · ${p.fingerprint.hostname}` : p.name;
  };
  // Acento de la pestaña: el modo más delicado de sus paneles (config > privilegiado).
  const tabAccent = (t: Tab) => {
    const modes = t.panes.filter((p) => !p.closed).map((p) => modeOf(p.fingerprint));
    return modes.includes("config") ? MODE_ACCENT.config : modes.includes("privileged") ? MODE_ACCENT.privileged : null;
  };

  return (
    <DialogsProvider onVaultChanged={refreshVault}>
      <div className="flex h-full">
        <aside className="flex w-64 shrink-0 flex-col border-r border-ink-800/80 bg-ink-900">
          <div className="flex items-center gap-2.5 px-4 pb-3 pt-4">
            <Logo size={26} />
            <span className="text-[15px] font-semibold tracking-tight text-ink-50">TermX</span>
            {edition()?.edition === "lite" && (
              <span data-testid="edition-badge" className="rounded bg-brand-500/15 px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide text-brand-300">Lite</span>
            )}
            {edition()?.portable && (
              <span data-testid="portable-badge" title={tr("edition.portableTitle", { dir: edition()!.dir })}
                className="rounded border border-ink-700 px-1.5 py-px text-[10px] font-medium text-ink-400">{tr("edition.portable")}</span>
            )}
          </div>
          <div className="px-3 pb-2">
            <button onClick={() => setPalette(true)} title={tr("app.searchHint")}
              className="flex w-full items-center gap-2 rounded-md border border-ink-700/70 bg-ink-950/50 px-2.5 py-1.5 text-left text-xs text-ink-500 transition-colors hover:border-ink-600 hover:text-ink-300">
              <Search size={14} aria-hidden />
              <span className="flex-1 truncate">{tr("app.search")}</span>
              <kbd className="rounded border border-ink-700 bg-ink-800/80 px-1.5 py-px font-sans text-[10px] text-ink-400">{shortcutHint("palette")}</kbd>
            </button>
          </div>
          <SessionTree nodes={nodes} onConnect={connectProfile} onEdit={setEditing} onChanged={refreshNodes} />
          <div className="border-t border-ink-800/80 p-2">
            <button onClick={() => setVaultOpen(true)}
              className="flex w-full items-center gap-2.5 rounded-md px-2.5 py-2 text-left text-sm text-ink-300 transition-colors hover:bg-ink-800 hover:text-ink-100">
              <span className={`grid h-7 w-7 place-items-center rounded-md ${unlocked ? "bg-emerald-500/15 text-emerald-400" : "bg-ink-800 text-ink-400"}`}>
                {unlocked ? <LockOpen size={15} aria-hidden /> : <Lock size={15} aria-hidden />}
              </span>
              {unlocked ? tr("app.vaultOpen") : tr("app.vaultLocked")}
            </button>
          </div>
        </aside>

        <div className="flex min-w-0 flex-1 flex-col">
          <nav className="flex h-11 shrink-0 items-end gap-1 overflow-x-auto border-b border-ink-800/80 bg-ink-900 px-2 text-sm">
            {tabs.map((t) => {
              const p = t.panes.find((x) => x.key === t.focus) ?? t.panes[0];
              const accent = tabAccent(t);
              return (
                <div key={t.key} data-testid="tab"
                  className={`group relative -mb-px flex h-9 shrink-0 items-center gap-2 rounded-t-lg border-t-2 border-b-2 px-3 transition-colors ${active === t.key ? "bg-ink-950 text-ink-50" : "text-ink-400 hover:bg-ink-800/60 hover:text-ink-200"}`}
                  style={{ borderTopColor: p.color ?? "transparent", borderBottomColor: accent ?? "transparent",
                    backgroundColor: accent && active !== t.key ? `${accent}14` : undefined }}
                  onContextMenu={(e) => {
                    if (!p.opened || p.closed) return;
                    e.preventDefault();
                    setVendorMenu({ x: e.clientX, y: e.clientY, tabKey: t.key, paneKey: p.key });
                  }}>
                  <button onClick={() => setActive(t.key)}
                    title={[p.fingerprint && fingerprintText(tr, p.fingerprint, !!p.forcedVendor),
                      p.closed ?? (p.opened ? openedText(tr, p.opened, p.tunnelCount) : p.name)].filter(Boolean).join("\n")}
                    className={`flex max-w-sm items-center gap-1.5 truncate ${p.closed ? "line-through opacity-70" : ""}`}>
                    {p.connecting && <span className="h-2 w-2 shrink-0 animate-pulse rounded-full bg-brand-400" />}
                    {!p.closed && <VendorBadge fp={p.fingerprint} forced={!!p.forcedVendor} />}
                    <span className="truncate">{tabTitle(t)}{t.panes.length > 1 ? ` (${t.panes.length})` : ""}</span>
                  </button>
                  <button onClick={() => closeTab(t.key)} aria-label={tr("app.closeTab")}
                    className={`grid h-5 w-5 place-items-center rounded text-ink-500 transition hover:bg-ink-700 hover:text-ink-100 ${active === t.key ? "" : "opacity-0 group-hover:opacity-100"}`}>
                    <X size={13} aria-hidden />
                  </button>
                </div>
              );
            })}
            <button onClick={openNewTab} aria-label={tr("app.newSession")} data-testid="new-tab"
              title={`${tr(`newtab.mode.${newTab.mode}`)} (${shortcutHint("newTab")})`}
              className={`mb-1 grid h-7 w-7 shrink-0 place-items-center rounded-md transition-colors ${active === null ? "bg-brand-500/15 text-brand-300" : "text-ink-400 hover:bg-ink-800 hover:text-ink-100"}`}>
              <Plus size={16} aria-hidden />
            </button>
          </nav>

          <div className="flex min-h-0 flex-1">
          <main className="relative min-h-0 min-w-0 flex-1">
            {active === null && (newTab.mode === "command" && !showForm ? (
              <CommandLauncher nodes={nodes}
                onConnect={(target, title, keepOpen) => openTab(newPane(target, title), !keepOpen)}
                onConnectProfile={(id, keepOpen) => void connectProfile(id, keepOpen)}
                onOpenForm={showQuickForm} onOpenLocal={() => void openLocal()}
                onSettings={() => setNewTabSettingsOpen(true)} />
            ) : (
              <ConnectForm key={showForm?.command ?? ""} nodes={nodes} initialCommand={showForm?.command}
                onConnect={(target, title, keepOpen) => openTab(newPane(target, title), !keepOpen)}
                onConnectProfile={(id, keepOpen) => void connectProfile(id, keepOpen)}
                onSettings={() => setNewTabSettingsOpen(true)} />
            ))}
            {tabs.map((t) => (
              <div key={t.key} className={`h-full w-full gap-px bg-ink-800/80 ${active === t.key ? "flex" : "hidden"} ${t.dir === "row" ? "flex-row" : "flex-col"}`}>
                {t.panes.map((p) => (
                  <TerminalPane key={`${p.key}:${p.epoch}`} target={p.target} autoReconnect={p.autoReconnect}
                    active={active === t.key} focused={t.focus === p.key}
                    onFocus={() => setTabs((ts) => ts.map((x) => (x.key === t.key ? { ...x, focus: p.key } : x)))}
                    onState={(patch) => {
                      updatePane(t.key, p.key, patch);
                      // Tras reconectar, la sesión nueva recupera el fabricante fijado a mano.
                      if (patch.opened && p.forcedVendor) void sessionSetVendor(patch.opened.id, p.forcedVendor);
                    }}
                    onShortcut={(e) => matchShortcut(e, true) !== null}
                    mirror={mirrorIds.length > 0 && multiTargets.includes(p.key) ? mirrorWrite : undefined}
                    intercept={p.target.kind === "local" && newTab.intercept ? localIntercept : undefined} />
                ))}
              </div>
            ))}
          </main>
          {sftpOpen && <SftpPanel sessionId={sshId} notSsh={liveNotSsh} onClose={() => setSftpOpen(false)} />}
          {scriptsOpen && (
            <ScriptsPanel session={live && focusedPane ? { id: live.id, name: focusedPane.fingerprint?.hostname ?? focusedPane.name } : null}
              allowed={allows(license, "scripting")} onUpgrade={() => setLicenseOpen(true)}
              onClose={() => setScriptsOpen(false)} />
          )}
          {copilotOpen && ai?.enabled && (
            <Suspense fallback={null}>
              <CopilotPanel model={ai.model} explainRequest={explainReq}
                session={live && focusedPane ? { id: live.id, name: focusedPane.name, fingerprint: focusedPane.fingerprint } : null}
                onOpenSettings={() => setAiSettingsOpen(true)}
                onClose={() => { setCopilotOpen(false); setExplainReq(0); }} />
            </Suspense>
          )}
          </div>

          {multiOpen && (
            <MultiExecBar sessions={liveSessions} targets={multiTargets.filter((k) => liveSessions.some((s) => s.key === k))}
              onTargets={setMultiTargets} mirror={mirror && canMultiExec} onMirror={setMirror} onNotice={setNotice}
              allowed={canMultiExec} onUpgrade={() => setLicenseOpen(true)}
              onClose={() => { setMultiOpen(false); setMirror(false); }} />
          )}
          <SnippetBar snippets={snippets} vendor={vendor} canSend={!!live} onSend={sendSnippet} onEdit={setEditingSnippet} />

          <footer className="flex h-8 shrink-0 items-center justify-between gap-4 border-t border-ink-800/80 bg-ink-900 px-3 text-xs text-ink-400">
            <span className="truncate text-ink-500" data-testid="status">{notice ?? paneStatus(focusedPane)}</span>
            <span className="flex shrink-0 items-center gap-0.5">
              {notice && <button onClick={() => setNotice(null)} className={statusBtn(false)}><X size={13} aria-hidden /></button>}
              {hasCap("multiExec") && (
                <button onClick={() => setMultiOpen((o) => !o)} title={`${tr("actions.multiExec")} (${shortcutHint("multiExec")})`}
                  aria-pressed={multiOpen} className={statusBtn(multiOpen)}><Layers size={13} aria-hidden />{tr("multiexec.title")}</button>
              )}
              {ai?.available && (
                <button onClick={toggleCopilot} data-testid="ai-toggle" aria-pressed={copilotOpen}
                  title={ai.enabled ? `${tr("actions.copilot")} (${shortcutHint("copilot")})` : tr("actions.aiSettings")}
                  className={statusBtn(copilotOpen)}>
                  <Sparkles size={13} aria-hidden />
                  <span className={`h-1.5 w-1.5 rounded-full ${ai.enabled ? "bg-emerald-400" : ai.starting ? "animate-pulse bg-brand-400" : "bg-ink-600"}`} />
                  {tr("ai.short")}
                </button>
              )}
              {hasCap("scripting") && (
                <button onClick={() => setScriptsOpen((o) => !o)} title={tr("actions.scripts")} aria-pressed={scriptsOpen}
                  data-testid="scripts-toggle" className={statusBtn(scriptsOpen)}><FileCode2 size={13} aria-hidden />{tr("scripts.short")}</button>
              )}
              <button onClick={() => setHighlightOpen(true)} title={tr("actions.highlight")}
                className={statusBtn(false)}><Highlighter size={13} aria-hidden />{tr("highlight.short")}</button>
              <button onClick={() => setLogsOpen(true)} title={tr("actions.logs")} data-testid="logs-toggle"
                className={statusBtn(false)}><FileText size={13} aria-hidden />{tr("logs.short")}</button>
              {hasCap("tunnels") && (
                <button onClick={() => setTunnelsOpen(true)} title={tr("actions.tunnels")}
                  className={statusBtn(false)}><ArrowLeftRight size={13} aria-hidden />{tr("tunnels.title")}</button>
              )}
              {hasCap("sftp") && (
                <button onClick={() => setSftpOpen((o) => !o)} title={tr("actions.sftp")} aria-pressed={sftpOpen}
                  className={statusBtn(sftpOpen)}><FolderOpen size={13} aria-hidden />{tr("sftp.title")}</button>
              )}
              <button onClick={() => setThemeMenu((o) => !o)} title={tr("theme.title")} aria-pressed={themeMenu}
                data-testid="theme-toggle" className={statusBtn(themeMenu)}>
                <Palette size={13} aria-hidden />{tr(`theme.${theme}`)}
              </button>
              {license && (
                <button onClick={() => setLicenseOpen(true)} title={tr("actions.license")} data-testid="license-toggle"
                  className="relative ml-1 rounded-md px-1.5 py-0.5 hover:bg-ink-800">
                  <span className={`rounded px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide ${TIER_STYLE[license.tier]}`}>
                    {tr(`license.tier.${license.tier}`)}
                  </span>
                  {update && <span className="absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-brand-400" title={tr("updates.available", { version: update.version })} />}
                </button>
              )}
              <span className="ml-1.5 flex items-center gap-1 border-l border-ink-800 pl-2.5 text-ink-500">
                <Languages size={13} aria-hidden />
                <select aria-label={tr("app.language")} title={tr("app.language")} value={lang}
                  onChange={(e) => setLang(e.target.value as Lang)}
                  className="rounded-md border border-transparent bg-transparent py-0.5 pl-1 text-xs text-ink-300 hover:border-ink-700">
                  {(Object.keys(LANGUAGES) as Lang[]).map((l) => <option key={l} value={l}>{LANGUAGES[l]}</option>)}
                </select>
              </span>
            </span>
          </footer>
        </div>
      </div>

      {editing && (
        <ProfileEditor request={editing} nodes={nodes} onClose={() => setEditing(null)}
          onSaved={() => { setEditing(null); refreshNodes(); }} />
      )}
      {vaultOpen && <VaultPanel onClose={() => setVaultOpen(false)} onChanged={refreshVault} />}
      {palette && <CommandPalette actions={actions} onConnect={connectProfile} onClose={() => setPalette(false)} />}
      {tunnelsOpen && (
        <TunnelsPanel sessionId={sshId} notSsh={liveNotSsh} onClose={() => setTunnelsOpen(false)}
          onCount={(n) => { if (activeTab && focusedPane) updatePane(activeTab.key, focusedPane.key, { tunnelCount: n }); }} />
      )}
      {editingSnippet !== undefined && (
        <SnippetEditor snippet={editingSnippet} onClose={() => setEditingSnippet(undefined)}
          onSaved={(all) => { setSnippets(all); setEditingSnippet(undefined); }} />
      )}
      {highlightOpen && <HighlightPanel onClose={() => setHighlightOpen(false)} />}
      {logsOpen && <LogSettingsPanel onClose={() => setLogsOpen(false)} />}
      {aiSettingsOpen && ai && (
        <Suspense fallback={null}>
          <AiSettingsPanel status={ai} onStatus={onAiStatus} onClose={() => setAiSettingsOpen(false)} />
        </Suspense>
      )}
      {vendorMenu && (() => {
        const pane = tabs.find((t) => t.key === vendorMenu.tabKey)?.panes.find((p) => p.key === vendorMenu.paneKey);
        return pane ? (
          <VendorMenu x={vendorMenu.x} y={vendorMenu.y} current={pane.forcedVendor ?? null}
            onPick={(v) => setVendor(vendorMenu.tabKey, vendorMenu.paneKey, v)} onClose={() => setVendorMenu(null)} />
        ) : null;
      })()}
      {themeMenu && <ThemeMenu onClose={() => setThemeMenu(false)} />}
      {newTabSettingsOpen && <NewTabSettings onClose={() => setNewTabSettingsOpen(false)} />}
      {licenseOpen && license && (
        <LicensePanel status={license} onStatus={setLicense} update={update} onUpdate={setUpdate}
          onClose={() => setLicenseOpen(false)} />
      )}
      <HostKeyDialog />
    </DialogsProvider>
  );
}
