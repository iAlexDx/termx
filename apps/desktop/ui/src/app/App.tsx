import { useCallback, useEffect, useRef, useState } from "react";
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
import { matchShortcut, shortcutHint, type Shortcut } from "./shortcuts";
import { LANGUAGES, useI18n, type Lang, type Translate } from "../i18n";
import { errorText } from "../i18n/errors";
import type { Fingerprint, OpenedSession } from "../ipc/session";

const VENDOR_NAMES: Record<string, string> = {
  linux: "Linux", cisco: "Cisco", huawei: "Huawei", hp_comware: "HPE Comware", hp_aruba: "HPE Aruba",
  juniper: "Juniper", nokia: "Nokia", mikrotik: "MikroTik", fortinet: "Fortinet",
};

/** Barra de estado: banner, huella de la llave del host y archivo de log. */
function openedText(tr: Translate, o: OpenedSession): string {
  const log = o.logPath ? tr("terminal.logInfo", { path: o.logPath }) : "";
  return tr("terminal.hostKeyInfo", { banner: o.banner, fp: o.hostFingerprint ?? "?" }) + log;
}

/** `Cisco · modo config · R1 · 95%` en el idioma activo. */
function fingerprintText(tr: Translate, fp: Fingerprint): string {
  const mode = (["user", "privileged", "config"] as const).find((m) => m === fp.mode) ?? "unknown";
  return tr("terminal.status", {
    vendor: VENDOR_NAMES[fp.vendor] ?? "?",
    mode: tr(`modes.${mode}`),
    host: fp.hostname ? ` · ${fp.hostname}` : "",
    conf: Math.round(fp.confidence * 100),
  });
}

interface Pane extends PaneState {
  key: number;
  target: Target;
  name: string;
  color?: string | null;
  autoReconnect: boolean;
  /** Cambiarlo vuelve a montar el panel = reconexión limpia con terminal nuevo. */
  epoch: number;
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

  const refreshNodes = useCallback(() => { profilesList().then(setNodes).catch(() => {}); }, []);
  const refreshVault = useCallback(() => { vaultStatus().then((s) => setUnlocked(s.unlocked)).catch(() => {}); }, []);
  useEffect(() => { refreshNodes(); refreshVault(); }, [refreshNodes, refreshVault]);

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
    return p.fingerprint ? `${p.name} · ${fingerprintText(tr, p.fingerprint)}` : p.name;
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
              return (
                <div key={t.key}
                  className={`flex shrink-0 items-center gap-2 rounded-t border-t-2 px-3 py-1.5 ${active === t.key ? "bg-neutral-950" : "text-neutral-400"}`}
                  style={{ borderTopColor: p.color ?? "transparent" }}>
                  <button onClick={() => setActive(t.key)} title={p.closed ?? (p.opened ? openedText(tr, p.opened) : p.name)}
                    className={`max-w-xs truncate ${p.closed ? "line-through opacity-70" : ""}`}>
                    {p.connecting && <span className="mr-1 animate-pulse text-sky-400">●</span>}
                    {tabTitle(t)}{t.panes.length > 1 ? ` (${t.panes.length})` : ""}
                  </button>
                  <button onClick={() => closeTab(t.key)} aria-label={tr("app.closeTab")}
                    className="text-neutral-500 hover:text-neutral-200">×</button>
                </div>
              );
            })}
            <button onClick={() => setActive(null)} aria-label={tr("app.newSession")} title={tr("app.quickConnectTitle", { key: shortcutHint("newTab") })}
              className={`px-3 py-1.5 ${active === null ? "text-sky-400" : "text-neutral-400"}`}>+</button>
          </nav>

          <main className="relative min-h-0 flex-1">
            {active === null && <ConnectForm onConnect={(target, title) => openTab(newPane(target, title))} />}
            {tabs.map((t) => (
              <div key={t.key} className={`h-full w-full gap-px bg-neutral-800 ${active === t.key ? "flex" : "hidden"} ${t.dir === "row" ? "flex-row" : "flex-col"}`}>
                {t.panes.map((p) => (
                  <TerminalPane key={`${p.key}:${p.epoch}`} target={p.target} autoReconnect={p.autoReconnect}
                    active={active === t.key} focused={t.focus === p.key}
                    onFocus={() => setTabs((ts) => ts.map((x) => (x.key === t.key ? { ...x, focus: p.key } : x)))}
                    onState={(patch) => updatePane(t.key, p.key, patch)}
                    onShortcut={(e) => matchShortcut(e, true) !== null} />
                ))}
              </div>
            ))}
          </main>

          <footer className="flex items-center justify-between gap-4 border-t border-neutral-800 bg-neutral-900 px-3 py-1 text-xs text-neutral-500">
            <span className="truncate">{notice ?? focusedPane?.closed ?? (focusedPane?.opened ? openedText(tr, focusedPane.opened) : tr("app.noActiveSession"))}</span>
            <span className="flex shrink-0 items-center gap-3">
              {notice && <button onClick={() => setNotice(null)} className="hover:text-neutral-200">×</button>}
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
      <HostKeyDialog />
    </DialogsProvider>
  );
}
