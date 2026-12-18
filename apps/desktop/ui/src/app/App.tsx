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
import { MultiExecBar, type MultiExecSession } from "../features/multiexec/MultiExecBar";
import type { AiStatus } from "../ipc/ai";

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
let nextKey = 1;

export function App() {
  const { t: tr, lang, setLang } = useI18n();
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

  const openTab = (pane: Pane) => {
    const key = nextKey++;
    setTabs((ts) => [...ts, { key, panes: [pane], dir: "row", focus: pane.key }]);
    setActive(key);
  };

  const connectProfile = async (id: string) => {
    try {
      const r = await profileResolve(id);
      openTab(newPane({ kind: "profile", id }, r.name, r.autoReconnect, r.color));
      refreshVault();
    } catch (e) {
      setNotice(errorText(tr, asCmdError(e)));
    }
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
  const mirrorIds = mirror && multiOpen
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
      case "newTab": setActive(null); break;
      case "closePane": if (activeTab && focusedPane) closePane(activeTab.key, focusedPane.key); break;
      case "splitRight": split("row"); break;
      case "splitDown": split("col"); break;
      case "multiExec": setMultiOpen((o) => !o); break;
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

  const actions: PaletteAction[] = [
    { id: "quick", label: tr("actions.quick"), hint: shortcutHint("newTab"), run: () => setActive(null) },
    { id: "newSession", label: tr("actions.newSaved"), run: () => setEditing({ mode: "new", kind: "session", parent: null }) },
    { id: "newFolder", label: tr("actions.newFolder"), run: () => setEditing({ mode: "new", kind: "folder", parent: null }) },
    { id: "vault", label: tr("actions.vault"), run: () => setVaultOpen(true) },
    { id: "sftp", label: tr("actions.sftp"), run: () => setSftpOpen((o) => !o) },
    { id: "tunnels", label: tr("actions.tunnels"), run: () => setTunnelsOpen(true) },
    { id: "snippets", label: tr("actions.snippets"), run: () => setEditingSnippet(null) },
    { id: "highlight", label: tr("actions.highlight"), run: () => setHighlightOpen(true) },
    { id: "multiExec", label: tr("actions.multiExec"), hint: shortcutHint("multiExec"), run: () => setMultiOpen((o) => !o) },
    { id: "aiSettings", label: tr("actions.aiSettings"), run: () => setAiSettingsOpen(true) },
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
    ...(Object.keys(LANGUAGES) as Lang[]).filter((l) => l !== lang).map((l) => (
      { id: `lang-${l}`, label: tr("actions.language", { name: LANGUAGES[l] }), run: () => setLang(l) })),
  ];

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
        <aside className="flex w-64 shrink-0 flex-col border-r border-neutral-800 bg-neutral-900/60">
          <div className="flex items-center justify-between border-b border-neutral-800 px-3 py-2">
            <span className="font-semibold tracking-tight">TermX</span>
            <button onClick={() => setPalette(true)} className="rounded border border-neutral-700 px-2 py-0.5 text-xs text-neutral-400 hover:text-neutral-200"
              title={tr("app.searchHint")}>{shortcutHint("palette")}</button>
          </div>
          <SessionTree nodes={nodes} onConnect={connectProfile} onEdit={setEditing} onChanged={refreshNodes} />
          <button onClick={() => setVaultOpen(true)}
            className="flex items-center gap-2 border-t border-neutral-800 px-3 py-2 text-left text-sm text-neutral-400 hover:text-neutral-200">
            <span className={unlocked ? "text-emerald-400" : "text-neutral-500"}>{unlocked ? "🔓" : "🔒"}</span>
            {unlocked ? tr("app.vaultOpen") : tr("app.vaultLocked")}
          </button>
        </aside>

        <div className="flex min-w-0 flex-1 flex-col">
          <nav className="flex items-center gap-1 overflow-x-auto border-b border-neutral-800 bg-neutral-900 px-2 text-sm">
            {tabs.map((t) => {
              const p = t.panes.find((x) => x.key === t.focus) ?? t.panes[0];
              const accent = tabAccent(t);
              return (
                <div key={t.key} data-testid="tab"
                  className={`flex shrink-0 items-center gap-2 rounded-t border-t-2 border-b-2 px-3 py-1 ${active === t.key ? "bg-neutral-950" : "text-neutral-400"}`}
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
                    {p.connecting && <span className="animate-pulse text-sky-400">●</span>}
                    {!p.closed && <VendorBadge fp={p.fingerprint} forced={!!p.forcedVendor} />}
                    <span className="truncate">{tabTitle(t)}{t.panes.length > 1 ? ` (${t.panes.length})` : ""}</span>
                  </button>
                  <button onClick={() => closeTab(t.key)} aria-label={tr("app.closeTab")}
                    className="text-neutral-500 hover:text-neutral-200">×</button>
                </div>
              );
            })}
            <button onClick={() => setActive(null)} aria-label={tr("app.newSession")} title={tr("app.quickConnectTitle", { key: shortcutHint("newTab") })}
              className={`px-3 py-1.5 ${active === null ? "text-sky-400" : "text-neutral-400"}`}>+</button>
          </nav>

          <div className="flex min-h-0 flex-1">
          <main className="relative min-h-0 min-w-0 flex-1">
            {active === null && <ConnectForm nodes={nodes} onConnect={(target, title) => openTab(newPane(target, title))} />}
            {tabs.map((t) => (
              <div key={t.key} className={`h-full w-full gap-px bg-neutral-800 ${active === t.key ? "flex" : "hidden"} ${t.dir === "row" ? "flex-row" : "flex-col"}`}>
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
                    mirror={mirrorIds.length > 0 && multiTargets.includes(p.key) ? mirrorWrite : undefined} />
                ))}
              </div>
            ))}
          </main>
          {sftpOpen && <SftpPanel sessionId={sshId} notSsh={liveNotSsh} onClose={() => setSftpOpen(false)} />}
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
              onTargets={setMultiTargets} mirror={mirror} onMirror={setMirror} onNotice={setNotice}
              onClose={() => { setMultiOpen(false); setMirror(false); }} />
          )}
          <SnippetBar snippets={snippets} vendor={vendor} canSend={!!live} onSend={sendSnippet} onEdit={setEditingSnippet} />

          <footer className="flex items-center justify-between gap-4 border-t border-neutral-800 bg-neutral-900 px-3 py-1 text-xs text-neutral-500">
            <span className="truncate" data-testid="status">{notice ?? paneStatus(focusedPane)}</span>
            <span className="flex shrink-0 items-center gap-3">
              {notice && <button onClick={() => setNotice(null)} className="hover:text-neutral-200">×</button>}
              <button onClick={() => setMultiOpen((o) => !o)} title={`${tr("actions.multiExec")} (${shortcutHint("multiExec")})`}
                aria-pressed={multiOpen} className={multiOpen ? "text-sky-400" : "hover:text-neutral-200"}>{tr("multiexec.title")}</button>
              {ai?.available && (
                <button onClick={toggleCopilot} data-testid="ai-toggle" aria-pressed={copilotOpen}
                  title={ai.enabled ? `${tr("actions.copilot")} (${shortcutHint("copilot")})` : tr("actions.aiSettings")}
                  className={`flex items-center gap-1 ${copilotOpen ? "text-sky-400" : "hover:text-neutral-200"}`}>
                  <span className={ai.enabled ? "text-emerald-400" : ai.starting ? "animate-pulse text-sky-400" : "text-neutral-600"}>●</span>
                  {tr("ai.short")}
                </button>
              )}
              <button onClick={() => setHighlightOpen(true)} title={tr("actions.highlight")}
                className="hover:text-neutral-200">{tr("highlight.short")}</button>
              <button onClick={() => setTunnelsOpen(true)} title={tr("actions.tunnels")}
                className="hover:text-neutral-200">{tr("tunnels.title")}</button>
              <button onClick={() => setSftpOpen((o) => !o)} title={tr("actions.sftp")} aria-pressed={sftpOpen}
                className={sftpOpen ? "text-sky-400" : "hover:text-neutral-200"}>{tr("sftp.title")}</button>
              <select aria-label={tr("app.language")} title={tr("app.language")} value={lang}
                onChange={(e) => setLang(e.target.value as Lang)}
                className="rounded border border-neutral-800 py-0.5 pl-1 text-xs">
                {(Object.keys(LANGUAGES) as Lang[]).map((l) => <option key={l} value={l}>{LANGUAGES[l]}</option>)}
              </select>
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
      <HostKeyDialog />
    </DialogsProvider>
  );
}
