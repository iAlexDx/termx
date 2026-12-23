import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { profileResolve, profileUpdate, profilesList, type ProfileNode } from "../ipc/profiles";
import { asCmdError } from "../ipc/error";
import type { Target } from "../ipc/session";
import { vaultStatus } from "../ipc/vault";
import { DialogsProvider } from "../features/dialogs/Dialogs";
import { AuthPromptDialog } from "../features/auth/AuthPromptDialog";
import { HostKeyDialog } from "../features/hostkey/HostKeyDialog";
import { CommandPalette, type PaletteAction } from "../features/palette/CommandPalette";
import { ProfileEditor } from "../features/profiles/ProfileEditor";
import { SessionTree, type EditRequest, type SessionStatus } from "../features/profiles/SessionTree";
import { ConnectForm } from "../features/sessions/ConnectForm";
import { CommandLauncher } from "../features/newtab/CommandLauncher";
import { localShells, rememberCommand, useNewTabSettings } from "../features/newtab/settings";
import { INTERCEPTED, commandTitle, parseCommand } from "../features/newtab/commandLine";
import { describeForLocal, quickTarget, savedRefs } from "../features/newtab/Understood";
import { TerminalPane, type PaneState } from "../features/terminal/TerminalPane";
import { SftpPanel } from "../features/sftp/SftpPanel";
import { TunnelsPanel } from "../features/tunnels/TunnelsPanel";
import { SnippetEditor, SnippetList } from "../features/snippets/SnippetBar";
import { appliesTo, payload, snippetsList, type Snippet } from "../ipc/snippets";
import { matchShortcut, shortcutHint, type Shortcut } from "./shortcuts";
import { LANGUAGES, useI18n, type Lang, type Translate } from "../i18n";
import { errorText } from "../i18n/errors";
import { VENDOR_BADGES, VENDOR_IDS, VENDOR_NAMES } from "./vendors";
import { orderedWriter, sessionLog, sessionSetVendor, writeSession, type OpenedSession } from "../ipc/session";
import { multiExecSend } from "../ipc/multiexec";
import { MODE_ACCENT, VendorMenu, fingerprintText, modeOf } from "../features/fingerprint/VendorBadge";
import { MultiExecBar, type MultiExecSession } from "../features/multiexec/MultiExecBar";
import type { AiStatus } from "../ipc/ai";
import { allows, licenseStatus, type LicenseStatus } from "../ipc/license";
import { updateCheck, updateStatus, type UpdateInfo } from "../ipc/updates";
import { TIER_STYLE } from "../features/license/LicensePanel";
import { ScriptsPanel } from "../features/scripts/ScriptsPanel";
import { edition, hasCap, type Capability } from "../ipc/edition";
import { loggingGet } from "../ipc/logging";
import {
  ArrowLeftRight, Columns2, Copy, FolderLock, FolderSync, Layers, ListTree, Lock, LockOpen, Plug, Plus, Search, Settings,
  Sparkles, SquareCode, SquareTerminal, X,
  ChevronDown, FileCode2, SquareArrowOutUpRight,
} from "lucide-react";
import { Logo } from "../components/Logo";
import { useTheme } from "../features/theme/ThemeProvider";
import { THEME_IDS } from "../features/theme/themes";
import { SettingsDialog, type SectionId } from "../features/settings/SettingsDialog";
import { DOCK, SIDEBAR, UI_DEFAULTS, dockMax, useUiSettings } from "../features/settings/uiSettings";
import { TransferTab, type TransferInit } from "../features/transfers/TransferTab";
import { PanePicker } from "../features/split/PanePicker";
import { ImportDialog } from "../features/import/ImportDialog";
import { SessionFinder } from "../features/finder/SessionFinder";

// IA local opcional: chunk diferido. Con la IA apagada no se descarga ni se ejecuta.
const CopilotPanel = lazy(() => import("../features/ai/CopilotPanel"));

/** Barra de estado: banner, huella de la llave del host, bastiones y túneles. */
function openedText(tr: Translate, o: OpenedSession, tunnels = o.tunnels.length): string {
  const head = o.hostFingerprint ? tr("terminal.hostKeyInfo", { banner: o.banner, fp: o.hostFingerprint }) : o.banner;
  const jumps = o.jumps > 0 ? tr("terminal.viaJumps", { n: o.jumps }) : "";
  const tun = tunnels > 0 ? tr("terminal.tunnelsOpen", { n: tunnels }) : "";
  return head + jumps + tun;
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
  /**
   * El nombre no lo escribió el usuario (conexión rápida, o sesión guardada cuyo nombre es su
   * dirección): con "Tomar el nombre del equipo" se cambia por el hostname del prompt.
   */
  autoName?: boolean;
  /** Panel vacío de la vista dividida, esperando "¿Qué sesión va en este panel?". */
  empty?: boolean;
}

/** Disposición de una pestaña dividida (hasta 4 paneles del mismo tamaño). */
type Layout = "row" | "col" | "grid";
/** Fracciones guardadas si coinciden con el número de columnas/filas; si no, partes iguales. */
const fracs = (f: number[] | undefined, k: number) => (f && f.length === k ? f : Array.from({ length: k }, () => 1 / k));
const starts = (f: number[]) => f.map((_, i) => f.slice(0, i).reduce((a, x) => a + x, 0));
/** Columnas y filas que tiene la disposición (para los separadores y las fracciones). */
function layoutAxes(n: number, dir: Layout): { cols: number; rows: number } {
  if (n <= 1) return { cols: 1, rows: 1 };
  if (dir === "grid" || n === 4) return n === 2 ? { cols: 2, rows: 1 } : { cols: 2, rows: 2 };
  return dir === "row" ? { cols: n, rows: 1 } : { cols: 1, rows: n };
}
/** Rectángulo (en %) de cada panel según su número, la disposición y las fracciones de la pestaña. */
function paneRects(n: number, dir: Layout, colF?: number[], rowF?: number[]): { l: number; t: number; w: number; h: number }[] {
  const ax = layoutAxes(n, dir);
  const c = fracs(colF, ax.cols).map((x) => x * 100), r = fracs(rowF, ax.rows).map((x) => x * 100);
  const cs = starts(c), rs = starts(r);
  if (ax.cols === 2 && ax.rows === 2) {
    const q = [{ l: 0, t: 0, w: c[0], h: r[0] }, { l: cs[1], t: 0, w: c[1], h: r[0] },
      { l: 0, t: rs[1], w: c[0], h: r[1] }, { l: cs[1], t: rs[1], w: c[1], h: r[1] }];
    return n === 3 ? [q[0], q[1], { l: 0, t: rs[1], w: 100, h: r[1] }] : q;
  }
  return Array.from({ length: n }, (_, i) => (ax.rows === 1
    ? { l: cs[i], t: 0, w: c[i], h: 100 }
    : { l: 0, t: rs[i], w: 100, h: r[i] }));
}
/** Separadores arrastrables entre paneles: eje, índice de la fracción y posición (en %). */
function paneDividers(n: number, dir: Layout, colF?: number[], rowF?: number[]) {
  const ax = layoutAxes(n, dir);
  const c = fracs(colF, ax.cols).map((x) => x * 100), r = fracs(rowF, ax.rows).map((x) => x * 100);
  const out: { axis: "cols" | "rows"; i: number; pos: number; from: number; to: number }[] = [];
  starts(c).slice(1).forEach((pos, k) => out.push({ axis: "cols", i: k, pos, from: 0, to: n === 3 && ax.rows === 2 ? r[0] : 100 }));
  starts(r).slice(1).forEach((pos, k) => out.push({ axis: "rows", i: k, pos, from: 0, to: 100 }));
  return out;
}
const MIN_FRAC = 0.12;

type Tab =
  | { key: number; kind: "term"; panes: Pane[]; dir: Layout; focus: number; cols?: number[]; rows?: number[] }
  /** Formulario "Nueva conexión" (o la línea de comando, según Ajustes › Pestaña nueva). */
  | { key: number; kind: "connect"; command?: string; asForm?: boolean }
  /** Transferencias sin terminal (SFTP), al estilo FileZilla. */
  | { key: number; kind: "xfer"; connectedTo: string | null; init?: TransferInit; initN?: number };
type TermTab = Extract<Tab, { kind: "term" }>;

type View = "sessions" | "snippets" | "copilot";
/** Panel bajo la terminal (franja "Herramientas de la sesión"). */
type Dock = "sftp" | "scripts";

const MAX_PANES = 4;
let nextKey = 1;

export function App() {
  const { t: tr, lang, setLang } = useI18n();
  const { theme, setTheme } = useTheme();
  const [ui, setUi] = useUiSettings();
  const [nodes, setNodes] = useState<ProfileNode[]>([]);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState<number | null>(null);
  const [editing, setEditing] = useState<EditRequest | null>(null);
  /** Importar sesiones en lote (Excel/CSV): carpeta destino, `null` = raíz. */
  const [importing, setImporting] = useState<{ base: ProfileNode | null } | null>(null);
  const [palette, setPalette] = useState(false);
  const [finder, setFinder] = useState<string | null>(null);
  const [unlocked, setUnlocked] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [view, setView] = useState<View>("sessions");
  const [dock, setDock] = useState<Dock | null>(null);
  const [splitMenu, setSplitMenu] = useState<{ x: number; y: number } | null>(null);
  /** Panel que se arrastra por su cabecera (`on` tras moverse unos píxeles) y panel de destino. */
  const [paneDrag, setPaneDrag] = useState<{ key: number; over: number | null; on: boolean } | null>(null);
  const mainRef = useRef<HTMLElement>(null);
  /** × de una pestaña dividida: separar en pestañas (por defecto) o cerrar todas sus sesiones. */
  const [closeMenu, setCloseMenu] = useState<{ x: number; y: number; tabKey: number; n: number } | null>(null);
  // Alto de la ventana: limita el panel inferior (alto - 260 px) al encoger la ventana.
  const [winH, setWinH] = useState(() => window.innerHeight);
  useEffect(() => {
    const on = () => setWinH(window.innerHeight);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  const [tunnelsOpen, setTunnelsOpen] = useState(false);
  const [snippets, setSnippets] = useState<Snippet[]>([]);
  /** `undefined` = editor cerrado; `null` = snippet nuevo. */
  const [editingSnippet, setEditingSnippet] = useState<Snippet | null | undefined>(undefined);
  const [multiOpen, setMultiOpen] = useState(false);
  /** Destinos de Multi-Exec por clave de panel. */
  const [multiTargets, setMultiTargets] = useState<number[]>([]);
  const [mirror, setMirror] = useState(false);
  const [vendorMenu, setVendorMenu] = useState<{ x: number; y: number; tabKey: number; paneKey: number } | null>(null);
  const [ai, setAi] = useState<AiStatus | null>(null);
  /** Se incrementa para pedir al copiloto "explicar el último error" (0 = nada pendiente). */
  const [explainReq, setExplainReq] = useState(0);
  const [license, setLicense] = useState<LicenseStatus | null>(null);
  const [settings, setSettings] = useState<SectionId | null>(null);
  /** Actualización encontrada (al arrancar o a mano) y aún no instalada. */
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [newTab] = useNewTabSettings();
  const [globalLog, setGlobalLog] = useState(false);
  const [quick, setQuick] = useState("");
  /** Último fabricante detectado de cada sesión guardada (árbol y buscador). */
  const [vendors, setVendors] = useState<Record<string, string>>({});

  // Portable pedido pero la carpeta no admite escritura: se avisa una vez al arrancar.
  useEffect(() => {
    const e = edition();
    if (e?.portableError) setNotice(tr("edition.portableFailed", { dir: e.dir }));
  }, []);

  // Un aviso ya mostrado quedaría en el idioma anterior.
  useEffect(() => setNotice(null), [lang]);
  // Los avisos de la barra de estado se van solos.
  useEffect(() => {
    if (!notice) return;
    const id = setTimeout(() => setNotice(null), 8000);
    return () => clearTimeout(id);
  }, [notice]);

  const refreshNodes = useCallback(() => { profilesList().then(setNodes).catch(() => {}); }, []);
  const refreshVault = useCallback(() => { vaultStatus().then((s) => setUnlocked(s.unlocked)).catch(() => {}); }, []);
  useEffect(() => { refreshNodes(); refreshVault(); snippetsList().then(setSnippets).catch(() => {}); }, [refreshNodes, refreshVault]);
  // El ajuste global de logs decide si la conexión rápida graba; se relee al cerrar Ajustes.
  useEffect(() => { if (settings === null) loggingGet().then((c) => setGlobalLog(c.enabled)).catch(() => {}); }, [settings]);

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

  const onAiStatus = (s: AiStatus) => { setAi(s); if (!s.enabled) setExplainReq(0); };
  /** Barra lateral: pulsar el icono de la vista abierta la pliega. */
  const showView = (v: View) => {
    if (view === v && ui.sidebarOpen) setUi({ sidebarOpen: false });
    else { setView(v); if (!ui.sidebarOpen) setUi({ sidebarOpen: true }); }
  };
  const toggleCopilot = () => showView("copilot");
  const explainError = () => { setView("copilot"); setUi({ sidebarOpen: true }); setExplainReq((n) => n + 1); };

  const updatePane = useCallback((tabKey: number, paneKey: number, patch: Partial<Pane>) =>
    setTabs((ts) => ts.map((t) => t.key !== tabKey || t.kind !== "term" ? t
      : { ...t, panes: t.panes.map((p) => (p.key === paneKey ? { ...p, ...patch } : p)) })), []);

  const newPane = (target: Target, name: string, opts: Partial<Pane> = {}): Pane =>
    ({ key: nextKey++, target, name, autoReconnect: false, epoch: 0, connecting: true, ...opts });

  /**
   * Abre una pestaña de terminal. `replace`: la pestaña "Nueva conexión" desde la que se
   * conectó se convierte en la terminal (misma posición). `activate = false`: se abre detrás.
   */
  const openTab = (pane: Pane, activate = true, replace?: number) => {
    const key = nextKey++;
    const tab: Tab = { key, kind: "term", panes: [pane], dir: "row", focus: pane.key };
    setTabs((ts) => {
      const i = replace === undefined ? -1 : ts.findIndex((t) => t.key === replace);
      if (i < 0) return [...ts, tab];
      const out = [...ts];
      out[i] = tab;
      return out;
    });
    if (activate || replace !== undefined) setActive(key);
    return pane.key;
  };

  const connectProfile = async (id: string, keepOpen = false, replace?: number, password?: string): Promise<number | null> => {
    try {
      const r = await profileResolve(id);
      const key = openTab(newPane({ kind: "profile", id, password }, r.name, {
        autoReconnect: r.autoReconnect, color: r.color, autoName: r.name === r.host,
      }), !keepOpen, replace);
      refreshVault();
      return key;
    } catch (e) {
      setNotice(errorText(tr, asCmdError(e)));
      return null;
    }
  };

  /** Terminal local con la shell elegida en Ajustes › Pestaña nueva. */
  const openLocal = async (replace?: number) => {
    const shells = await localShells();
    const shell = newTab.localShell || undefined;
    const name = shells.find((s) => s.id === shell)?.name ?? shells[0]?.name ?? tr("newtab.mode.local");
    openTab(newPane({ kind: "local", shell }, name), true, replace);
  };
  /** Pestaña "Nueva conexión" (formulario o línea de comando). */
  const openConnect = (command?: string, asForm = false) => {
    const key = nextKey++;
    setTabs((ts) => [...ts, { key, kind: "connect", command, asForm }]);
    setActive(key);
  };
  /** Botón + y Ctrl+Shift+T: lo que diga Ajustes › Pestaña nueva (por defecto, terminal local). */
  const openNewTab = () => {
    if (newTab.mode === "local") void openLocal();
    else openConnect();
  };
  /** Transferencias: solo una pestaña sin conectar a la vez; otro clic lleva a esa. */
  const openTransfers = (init?: TransferInit) => {
    const idle = tabs.find((t) => t.kind === "xfer" && !t.connectedTo);
    if (idle) {
      if (init) setTabs((ts) => ts.map((x) => (x.key === idle.key && x.kind === "xfer" ? { ...x, init, initN: (x.initN ?? 0) + 1 } : x)));
      setActive(idle.key);
      return;
    }
    const key = nextKey++;
    setTabs((ts) => [...ts, { key, kind: "xfer", connectedTo: null, init }]);
    setActive(key);
  };

  // ssh/telnet/serial/open escritos en la terminal local se abren en una pestaña de TermX.
  const saved = useMemo(() => savedRefs(nodes), [nodes]);
  const caps = { telnet: hasCap("telnet"), serial: hasCap("serial") };
  const parseLocal = (line: string) => {
    const word = line.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
    return INTERCEPTED.includes(word) || line.trim().startsWith("/S ") ? parseCommand(line, saved, caps) : null;
  };
  const openParsed = (line: string, replace?: number): boolean => {
    const r = parseCommand(line, saved, caps);
    if (!r?.ok) return false;
    rememberCommand(line.trim());
    const c = r.command;
    if (c.kind === "profile") void connectProfile(c.id, false, replace);
    else openTab(newPane(quickTarget(c, globalLog), commandTitle(c), { autoName: true }), true, replace);
    return true;
  };
  const localIntercept = {
    describe: (line: string) => {
      const r = parseLocal(line);
      // Mientras solo está la primera palabra (`ssh`), aún no hay nada que corregir.
      if (!r || (!r.ok && line.trim().split(/\s+/).length < 2)) return null;
      return describeForLocal(tr, r);
    },
    open: (line: string) => (parseLocal(line)?.ok ? openParsed(line) : false),
  };

  /** Barra de conexión rápida de la cabecera: un comando conecta; otro texto busca en las sesiones. */
  const submitQuick = () => {
    const line = quick.trim();
    if (!line) return;
    if (openParsed(line)) { setQuick(""); return; }
    setFinder(line);
    setQuick("");
  };

  const activeTab = tabs.find((t) => t.key === active) ?? null;
  const activeTerm: TermTab | null = activeTab?.kind === "term" ? activeTab : null;
  const focusedPane = activeTerm?.panes.find((p) => p.key === activeTerm.focus) ?? null;
  // Sesión conectada del panel enfocado (SFTP, túneles, snippets y log actúan sobre ella).
  const live = focusedPane?.opened && !focusedPane.closed && !focusedPane.connecting ? focusedPane.opened : null;
  const sshId = live?.protocol === "ssh" ? live.id : null;
  const liveNotSsh = !!live && live.protocol !== "ssh";
  const vendor = live ? focusedPane?.fingerprint?.vendor : undefined;
  const canLog = !!live && focusedPane?.target.kind !== "local";
  const recording = canLog && !!live?.logPath;
  const sendSnippet = (s: Snippet) => {
    if (!live) { setNotice(tr("snippets.noSession")); return; }
    void writeSession(live.id, payload(s));
  };

  // SFTP solo existe con una sesión SSH conectada: si se pierde, la barra vuelve a Sesiones.
  const sftpOk = sshId !== null && hasCap("sftp");
  const shownView: View = view === "copilot" && !ai?.available ? "sessions" : view;
  // El panel de herramientas solo existe con una pestaña de terminal; SFTP, solo con SSH conectado.
  const shownDock: Dock | null = !activeTerm ? null : dock === "sftp" && !sftpOk ? null : dock;
  const toggleDock = (d: Dock) => setDock((cur) => (cur === d && shownDock === d ? null : d));
  const sftpHint = sftpOk ? tr("ui.sftpConnected")
    : liveNotSsh ? tr("ui.sftpOnlySsh")
    : focusedPane?.closed && (focusedPane.opened?.protocol ?? "ssh") === "ssh" && focusedPane.target.kind !== "local" ? tr("ui.sftpAfterReconnect") : "";
  /** Misma sesión en la ventana de Transferencias (sitio guardado o datos de la conexión rápida). */
  const transfersFromPane = () => {
    const tg = focusedPane?.target;
    if (!tg) return openTransfers();
    if (tg.kind === "profile") openTransfers({ site: tg.id });
    else if (tg.kind === "quick") openTransfers({ host: tg.host, user: tg.user, port: tg.port });
    else openTransfers();
  };

  const termPanes = tabs.flatMap((t) => (t.kind === "term" ? t.panes : []));
  // Sesiones conectadas de todas las pestañas (Multi-Exec).
  const liveSessions: MultiExecSession[] = termPanes
    .filter((p) => p.opened && !p.closed && !p.connecting)
    .map((p) => ({
      key: p.key, sessionId: p.opened!.id, name: p.fingerprint?.hostname ?? p.name,
      fingerprint: p.fingerprint, forced: !!p.forcedVendor,
    }));
  const mirrorIds = mirror && multiOpen && canMultiExec
    ? liveSessions.filter((s) => multiTargets.includes(s.key)).map((s) => s.sessionId) : [];
  const mirrorTo = useRef(mirrorIds);
  mirrorTo.current = mirrorIds;
  const mirrorWrite = useMemo(() => orderedWriter((data) => multiExecSend(mirrorTo.current, data)), []);

  // Círculos del árbol: verde = alguna pestaña conectada; rojo = se cayó con la pestaña abierta.
  const status = useMemo(() => {
    const out: Record<string, SessionStatus> = {};
    for (const p of termPanes) {
      if (p.target.kind !== "profile") continue;
      const id = p.target.id;
      if (p.opened && !p.closed && !p.connecting) out[id] = "up";
      else if (p.closed && p.lost && out[id] !== "up") out[id] = "down";
    }
    return out;
  }, [termPanes]);

  const setVendor = (tabKey: number, paneKey: number, v: string | null) => {
    const pane = termPanes.find((p) => p.key === paneKey);
    if (!pane?.opened || pane.closed) return;
    updatePane(tabKey, paneKey, { forcedVendor: v });
    sessionSetVendor(pane.opened.id, v).catch((e) => setNotice(errorText(tr, asCmdError(e))));
  };

  /** Nombre automático: hostname/sysname del prompt, si el nombre no lo escribió el usuario. */
  const onPaneState = (tabKey: number, p: Pane, patch: PaneState) => {
    const extra: Partial<Pane> = {};
    const host = patch.fingerprint?.hostname;
    if (host && p.autoName && ui.autoName && host !== p.name) {
      extra.name = host;
      extra.autoName = false;
      if (p.target.kind === "profile") {
        const node = nodes.find((n) => n.id === (p.target as { id: string }).id);
        // Solo si sigue siendo la dirección (nadie lo cambió mientras tanto).
        if (node && node.name === node.settings.host) {
          void profileUpdate(node.id, host, node.settings, node.notes).then(refreshNodes).catch(() => {});
        }
      }
    }
    if (patch.fingerprint && p.target.kind === "profile" && patch.fingerprint.vendor !== "unknown") {
      const id = p.target.id;
      const v = patch.fingerprint.vendor;
      setVendors((m) => (m[id] === v ? m : { ...m, [id]: v }));
    }
    updatePane(tabKey, p.key, { ...patch, ...extra });
    // Tras reconectar, la sesión nueva recupera el fabricante fijado a mano.
    if (patch.opened && p.forcedVendor) void sessionSetVendor(patch.opened.id, p.forcedVendor);
  };

  const closePane = (tabKey: number, paneKey: number) => {
    setTabs((ts) => {
      const out: Tab[] = [];
      for (const t of ts) {
        if (t.key !== tabKey || t.kind !== "term") { out.push(t); continue; }
        const panes = t.panes.filter((p) => p.key !== paneKey);
        if (panes.length) out.push({ ...t, panes, focus: panes.some((p) => p.key === t.focus) ? t.focus : panes[0].key });
      }
      if (!out.some((t) => t.key === active)) setActive(out.length ? out[out.length - 1].key : null);
      return out;
    });
  };

  const closeTab = (tabKey: number) => {
    setTabs((ts) => {
      const i = ts.findIndex((t) => t.key === tabKey);
      const out = ts.filter((t) => t.key !== tabKey);
      if (active === tabKey) setActive(out.length ? out[Math.min(i, out.length - 1)].key : null);
      return out;
    });
  };

  /** Paneles que pueden entrar en la vista dividida activa: sesiones abiertas en otras pestañas. */
  const freePanes = () => (activeTerm ? termPanes.filter((x) => !x.empty && !activeTerm.panes.includes(x)) : []);
  const freeSlots = () => freePanes().length - (activeTerm?.panes.filter((x) => x.empty).length ?? 0);
  /** Arrastrar un panel por su cabecera y soltarlo sobre otro de la misma pestaña los intercambia. */
  const startPaneDrag = (e: React.MouseEvent, tabKey: number, key: number) => {
    if (e.button !== 0) return;
    const x0 = e.clientX, y0 = e.clientY;
    let state = { key, over: null as number | null, on: false };
    const move = (ev: MouseEvent) => {
      if (!state.on && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 5) return;
      const el = (document.elementFromPoint(ev.clientX, ev.clientY) as HTMLElement | null)?.closest<HTMLElement>("[data-pane-key]");
      const over = el && Number(el.dataset.tabKey) === tabKey ? Number(el.dataset.paneKey) : null;
      state = { key, over, on: true };
      setPaneDrag(state);
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      document.body.style.cursor = "";
      if (state.on && state.over !== null && state.over !== key) {
        const other = state.over;
        setTabs((ts) => ts.map((t) => {
          if (t.key !== tabKey || t.kind !== "term") return t;
          const a = t.panes.findIndex((p) => p.key === key), b = t.panes.findIndex((p) => p.key === other);
          if (a < 0 || b < 0) return t;
          const panes = [...t.panes];
          [panes[a], panes[b]] = [panes[b], panes[a]];
          return { ...t, panes };
        }));
      }
      setPaneDrag(null);
    };
    document.body.style.cursor = "grabbing";
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };
  /** Separador entre paneles: reparte el espacio de los dos vecinos (mínimo 12 % cada uno). */
  const startDividerDrag = (e: React.MouseEvent, tab: TermTab, axis: "cols" | "rows", i: number) => {
    e.preventDefault();
    const box = mainRef.current?.getBoundingClientRect();
    if (!box) return;
    const ax = layoutAxes(tab.panes.length, tab.dir);
    const f0 = fracs(tab[axis], axis === "cols" ? ax.cols : ax.rows);
    const p0 = axis === "cols" ? e.clientX : e.clientY;
    const size = axis === "cols" ? box.width : box.height;
    const move = (ev: MouseEvent) => {
      const d = ((axis === "cols" ? ev.clientX : ev.clientY) - p0) / size;
      const pair = f0[i] + f0[i + 1];
      const a = Math.min(pair - MIN_FRAC, Math.max(MIN_FRAC, f0[i] + d));
      const f = [...f0];
      f[i] = a;
      f[i + 1] = pair - a;
      setTabs((ts) => ts.map((x) => (x.key === tab.key && x.kind === "term" ? { ...x, [axis]: f } : x)));
    };
    const up = () => {
      document.body.style.cursor = "";
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
    document.body.style.cursor = axis === "cols" ? "col-resize" : "row-resize";
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };
  /** Sesiones borradas del árbol: se cierran sus paneles abiertos (y las pestañas que queden vacías). */
  const closeSessionsOf = (ids: string[]) => {
    const gone = new Set(ids);
    setTabs((ts) => {
      const out = ts.flatMap((t): Tab[] => {
        if (t.kind !== "term") return [t];
        const panes = t.panes.filter((p) => !(p.target.kind === "profile" && gone.has(p.target.id)));
        if (panes.length === t.panes.length) return [t];
        return panes.length ? [{ ...t, panes, focus: panes.some((p) => p.key === t.focus) ? t.focus : panes[0].key }] : [];
      });
      if (!out.some((t) => t.key === active)) setActive(out.length ? out[out.length - 1].key : null);
      return out;
    });
  };
  /** Divide la pestaña activa: añade un panel vacío (con 4 paneles, cuadrícula 2×2). */
  const split = (dir: "row" | "col") => {
    if (!activeTerm || activeTerm.panes.length >= MAX_PANES) return;
    if (freeSlots() <= 0) { setNotice(tr("split.needSession")); return; }
    const pane = newPane({ kind: "local" }, "", { empty: true, connecting: false });
    setTabs((ts) => ts.map((t) => {
      if (t.key !== activeTerm.key || t.kind !== "term") return t;
      const n = t.panes.length + 1;
      const d: Layout = n === 4 ? "grid" : t.panes.length === 1 ? dir : t.dir === dir ? dir : "grid";
      return { ...t, dir: d, panes: [...t.panes, pane], focus: pane.key };
    }));
  };
  /** Cuadrícula 2×2: solo tantos paneles como sesiones abiertas haya, hasta 4. */
  const grid2x2 = () => {
    if (!activeTerm) return;
    const n = Math.min(MAX_PANES - activeTerm.panes.length, freeSlots());
    if (n <= 0 && activeTerm.panes.length < 2) { setNotice(tr("split.needSession")); return; }
    const add = Array.from({ length: Math.max(0, n) }, () => newPane({ kind: "local" }, "", { empty: true, connecting: false }));
    setTabs((ts) => ts.map((t) => (t.key !== activeTerm.key || t.kind !== "term" ? t
      : { ...t, dir: "grid", panes: [...t.panes, ...add], focus: add[0]?.key ?? t.focus })));
  };
  /**
   * Quitar división: el panel con el foco (o el primero, desde la × de la pestaña) se queda;
   * los demás pasan a sus propias pestañas, justo detrás.
   */
  const unsplit = (tabKey = activeTerm?.key, keepFirst = false) => {
    const tab = tabs.find((t) => t.key === tabKey);
    if (!tab || tab.kind !== "term" || tab.panes.length < 2) return;
    const named = tab.panes.filter((p) => !p.empty);
    const keep = (keepFirst ? undefined : named.find((p) => p.key === tab.focus)) ?? named[0];
    if (!keep) { closeTab(tab.key); return; }
    const rest = named.filter((p) => p.key !== keep.key);
    setTabs((ts) => ts.flatMap((t) => (t.key !== tab.key || t.kind !== "term" ? [t] : [
      { ...t, dir: "row" as Layout, panes: [keep], focus: keep.key },
      ...rest.map((p): Tab => ({ key: nextKey++, kind: "term", panes: [p], dir: "row", focus: p.key })),
    ])));
  };
  /** "Llevar a su propia pestaña": el panel sale de la vista dividida sin reconectar. */
  const detachPane = (tabKey: number, paneKey: number) => {
    const key = nextKey++;
    setTabs((ts) => {
      const src = ts.find((t) => t.key === tabKey);
      const pane = src?.kind === "term" ? src.panes.find((p) => p.key === paneKey) : undefined;
      if (!pane || src?.kind !== "term" || src.panes.length < 2) return ts;
      const out = ts.flatMap((t): Tab[] => {
        if (t.key !== tabKey || t.kind !== "term") return [t];
        const panes = t.panes.filter((p) => p.key !== paneKey);
        return [{ ...t, panes, focus: panes.some((p) => p.key === t.focus) ? t.focus : panes[0].key },
          { key, kind: "term", panes: [pane], dir: "row", focus: pane.key }];
      });
      return out;
    });
    setActive(key);
  };
  /** Llena un panel vacío: con un panel abierto en otra pestaña (se mueve) o con uno nuevo. */
  const fillPane = (tabKey: number, slotKey: number, with_: Pane | number) => {
    setTabs((ts) => {
      let moved: Pane | undefined;
      let out = ts;
      if (typeof with_ === "number") {
        out = ts.flatMap((t): Tab[] => {
          if (t.kind !== "term" || t.key === tabKey) return [t];
          const p = t.panes.find((x) => x.key === with_);
          if (!p) return [t];
          moved = p;
          const panes = t.panes.filter((x) => x.key !== with_);
          return panes.length ? [{ ...t, panes, focus: panes.some((x) => x.key === t.focus) ? t.focus : panes[0].key }] : [];
        });
        if (!moved) return ts;
      }
      const pane = typeof with_ === "number" ? moved! : with_;
      return out.map((t) => (t.key !== tabKey || t.kind !== "term" ? t
        : { ...t, panes: t.panes.map((p) => (p.key === slotKey ? pane : p)), focus: pane.key }));
    });
  };
  const profilePane = async (id: string): Promise<Pane | null> => {
    try {
      const r = await profileResolve(id);
      return newPane({ kind: "profile", id }, r.name, { autoReconnect: r.autoReconnect, color: r.color, autoName: r.name === r.host });
    } catch (e) {
      setNotice(errorText(tr, asCmdError(e)));
      return null;
    }
  };
  /** Dirección que se muestra junto a una sesión abierta (equipo, puerto serie o "local"). */
  const paneHost = (p: Pane) => {
    const tg = p.target;
    if (tg.kind === "quick") return tg.host;
    if (tg.kind === "profile") { const n = nodes.find((x) => x.id === tg.id); return n ? (n.settings.host ?? n.settings.serial?.port ?? "") : ""; }
    return tg.kind === "local" ? tr("split.local") : "";
  };
  /** "Abrir en vista dividida" (menú del árbol): la sesión entra como panel de la pestaña activa. */
  const openInSplit = async (id: string) => {
    if (!activeTerm || activeTerm.panes.length >= MAX_PANES) { void connectProfile(id); return; }
    const pane = await profilePane(id);
    if (!pane) return;
    const tabKey = activeTerm.key;
    setTabs((ts) => ts.map((t) => {
      if (t.key !== tabKey || t.kind !== "term") return t;
      const slot = t.panes.find((p) => p.empty);
      if (slot) return { ...t, panes: t.panes.map((p) => (p === slot ? pane : p)), focus: pane.key };
      const n = t.panes.length + 1;
      return { ...t, dir: n === 4 ? "grid" : t.panes.length === 1 ? "row" : t.dir, panes: [...t.panes, pane], focus: pane.key };
    }));
    refreshVault();
  };
  const duplicate = () => {
    if (!focusedPane || focusedPane.empty) return;
    openTab(newPane(focusedPane.target, focusedPane.name, { autoReconnect: focusedPane.autoReconnect, color: focusedPane.color }));
  };
  /** Botón Log (REC): graba o deja de grabar la sesión del panel enfocado. */
  const toggleLog = async () => {
    if (!live || !canLog || !activeTerm || !focusedPane) { setNotice(tr("ui.logNeedsSession")); return; }
    try {
      const path = await sessionLog(live.id, !live.logPath);
      updatePane(activeTerm.key, focusedPane.key, { opened: { ...live, logPath: path } });
      setNotice(path ? tr("ui.logStarted", { path }) : tr("ui.logStopped"));
    } catch (e) {
      setNotice(errorText(tr, asCmdError(e)));
    }
  };
  const connectAll = async (ids: string[], multi: boolean) => {
    const keys: number[] = [];
    for (const [i, id] of ids.entries()) {
      const k = await connectProfile(id, i !== ids.length - 1);
      if (k !== null) keys.push(k);
    }
    if (multi && hasCap("multiExec")) { setMultiTargets(keys); setMultiOpen(true); }
  };

  const run = (s: Shortcut) => {
    switch (s) {
      case "palette": setPalette(true); break;
      case "finder": setFinder(""); break;
      case "settings": setSettings("general"); break;
      case "log": void toggleLog(); break;
      case "scripts": if (activeTerm) toggleDock("scripts"); break;
      case "sftp": if (sftpOk) toggleDock("sftp"); break;
      case "newTab": openNewTab(); break;
      case "closePane":
        if (activeTerm && focusedPane) closePane(activeTerm.key, focusedPane.key);
        else if (activeTab) closeTab(activeTab.key);
        break;
      case "splitRight": split("row"); break;
      case "splitDown": split("col"); break;
      case "multiExec": if (hasCap("multiExec")) setMultiOpen((o) => !o); break;
      case "copilot": if (ai?.available) toggleCopilot(); break;
      case "reconnect":
        if (activeTerm && focusedPane) updatePane(activeTerm.key, focusedPane.key, { epoch: focusedPane.epoch + 1, closed: undefined, lost: false });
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
    sftp: "sftp", tunnels: "tunnels", multiExec: "multiExec", aiSettings: "ai", scripts: "scripting", transfers: "sftp",
  };
  const allActions: PaletteAction[] = [
    { id: "quick", label: tr("actions.quick"), run: () => openConnect(undefined, true) },
    { id: "openLocal", label: tr("actions.openLocal"), run: () => void openLocal() },
    { id: "transfers", label: tr("ui.transfers"), run: () => openTransfers() },
    { id: "finder", label: tr("finder.title"), hint: shortcutHint("finder"), run: () => setFinder("") },
    { id: "settings", label: tr("settings.title"), hint: shortcutHint("settings"), run: () => setSettings("general") },
    { id: "newTabSettings", label: tr("actions.newTabSettings"), run: () => setSettings("newtab") },
    { id: "newSession", label: tr("actions.newSaved"), run: () => setEditing({ mode: "new", kind: "session", parent: null }) },
    { id: "newFolder", label: tr("actions.newFolder"), run: () => setEditing({ mode: "new", kind: "folder", parent: null }) },
    { id: "vault", label: tr("actions.vault"), run: () => setSettings("vault") },
    ...(sftpOk ? [{ id: "sftp", label: tr("actions.sftp"), hint: shortcutHint("sftp"), run: () => setDock("sftp") }] : []),
    { id: "tunnels", label: tr("actions.tunnels"), run: () => setTunnelsOpen(true) },
    { id: "snippets", label: tr("actions.snippets"), run: () => setEditingSnippet(null) },
    { id: "highlight", label: tr("actions.highlight"), run: () => setSettings("highlight") },
    { id: "logs", label: tr("actions.logs"), run: () => setSettings("logs") },
    ...(canLog ? [{ id: "log", label: recording ? tr("ui.logStop") : tr("ui.logStart"), hint: shortcutHint("log"), run: () => void toggleLog() }] : []),
    { id: "multiExec", label: tr("actions.multiExec"), hint: shortcutHint("multiExec"), run: () => setMultiOpen((o) => !o) },
    { id: "aiSettings", label: tr("actions.aiSettings"), run: () => setSettings("ai") },
    { id: "scripts", label: tr("actions.scripts"), hint: shortcutHint("scripts"), run: () => setDock("scripts") },
    { id: "license", label: tr("actions.license"), run: () => setSettings("license") },
    ...(ai?.enabled ? [
      { id: "copilot", label: tr("actions.copilot"), hint: shortcutHint("copilot"), run: () => { setView("copilot"); setUi({ sidebarOpen: true }); } },
      ...(live ? [{ id: "explainError", label: tr("actions.explainError"), run: explainError }] : []),
    ] : []),
    ...(live && activeTerm && focusedPane ? [null, ...VENDOR_IDS].map((v) => ({
      id: `vendor-${v ?? "auto"}`,
      label: tr("actions.vendorOf", { name: v ? VENDOR_NAMES[v] : tr("tab.auto") }),
      run: () => setVendor(activeTerm.key, focusedPane.key, v),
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

  const paneTitle = (p: Pane) => p.name;
  const tabTitle = (t: Tab) => {
    if (t.kind === "connect") return t.asForm || newTab.mode !== "command" ? tr("ui.newConnection") : tr("newtab.mode.command");
    if (t.kind === "xfer") return t.connectedTo ?? tr("ui.transfers");
    const p = t.panes.find((x) => x.key === t.focus) ?? t.panes[0];
    const first = t.panes.find((x) => !x.empty) ?? p;
    return t.panes.length > 1 ? tr("split.tabTitle", { name: paneTitle(first) || tr("split.empty"), n: t.panes.length - 1 }) : paneTitle(p);
  };
  // Acento de la pestaña: el modo más delicado de sus paneles (config > privilegiado).
  const tabAccent = (t: TermTab) => {
    const modes = t.panes.filter((p) => !p.closed).map((p) => modeOf(p.fingerprint));
    return modes.includes("config") ? MODE_ACCENT.config : modes.includes("privileged") ? MODE_ACCENT.privileged : null;
  };

  // Redimensionar la barra lateral arrastrando su borde.
  /** Bordes arrastrables: barra lateral (ancho) y panel bajo la terminal (alto). */
  const drag = (e: React.MouseEvent, axis: "x" | "y", apply: (delta: number) => void) => {
    e.preventDefault();
    const p0 = axis === "x" ? e.clientX : e.clientY;
    const cursor = document.body.style.cursor;
    document.body.style.cursor = axis === "x" ? "col-resize" : "row-resize";
    const move = (ev: MouseEvent) => apply((axis === "x" ? ev.clientX : ev.clientY) - p0);
    const up = () => {
      document.body.style.cursor = cursor;
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };
  const startResize = (e: React.MouseEvent) => {
    const w0 = ui.sidebarWidth;
    drag(e, "x", (d) => setUi({ sidebarWidth: Math.min(SIDEBAR.max, Math.max(SIDEBAR.min, w0 + d)) }));
  };
  const dockHeight = Math.min(ui.dockHeight, dockMax(winH));
  const startDockResize = (e: React.MouseEvent) => {
    const h0 = dockHeight;
    drag(e, "y", (d) => setUi({ dockHeight: Math.min(dockMax(window.innerHeight), Math.max(DOCK.min, h0 - d)) }));
  };

  const rail: { id: View; label: string; icon: typeof ListTree; hint?: string }[] = [
    { id: "sessions", label: tr("tree.title"), icon: ListTree },
    { id: "snippets", label: tr("snippets.title"), icon: SquareCode },
    ...(ai?.available && hasCap("ai") ? [{ id: "copilot" as View, label: tr("ai.copilot"), icon: Sparkles, hint: shortcutHint("copilot") }] : []),
  ];

  const tools: { id: string; label: string; tip: string; icon: React.ComponentType<{ size?: number; className?: string }>; run: () => void; pressed?: boolean; disabled?: boolean; sep?: boolean; hidden?: boolean }[] = [
    { id: "connect", label: tr("ui.connect"), tip: tr("ui.connectTip"), icon: Plug, run: () => openConnect(undefined, true) },
    { id: "transfers", label: tr("ui.transfers"), tip: tr("ui.transfersTip"), icon: FolderSync, run: () => openTransfers(), hidden: !hasCap("sftp") },
    { id: "duplicate", label: tr("ui.duplicate"), tip: tr("ui.duplicateTip"), icon: Copy, run: duplicate, disabled: !focusedPane },
    { id: "multiexec", label: tr("multiexec.title"), tip: `${tr("actions.multiExec")} (${shortcutHint("multiExec")})`, icon: Layers,
      run: () => setMultiOpen((o) => !o), pressed: multiOpen, sep: true, hidden: !hasCap("multiExec") },
    { id: "log", label: tr("ui.log"), tip: `${recording ? tr("ui.logStop") : tr("ui.logStart")} (${shortcutHint("log")})`, icon: CircleRec,
      run: () => void toggleLog(), pressed: recording, disabled: !canLog },
    { id: "split", label: tr("ui.split"), tip: tr("ui.splitTip"), icon: Columns2, run: () => {
        const r = document.querySelector('[data-tool="split"]')?.getBoundingClientRect();
        setSplitMenu(r ? { x: r.left, y: r.bottom + 4 } : { x: 200, y: 100 });
      }, pressed: (activeTerm?.panes.length ?? 0) > 1, disabled: !activeTerm },
  ];

  const statusLeft = (() => {
    if (notice) return { dot: null, text: notice };
    if (activeTab?.kind === "xfer") return { dot: activeTab.connectedTo ? "up" : null, text: activeTab.connectedTo ? tr("ui.xferConnected", { host: activeTab.connectedTo }) : tr("ui.transfers") };
    const p = focusedPane;
    if (!p) return { dot: null, text: tr("app.noActiveSession") };
    if (p.connecting) return { dot: "wait", text: tr("ui.connecting") };
    if (p.closed) return { dot: p.lost ? "down" : null, text: p.closed };
    if (!p.opened) return { dot: null, text: tr("app.noActiveSession") };
    return { dot: "up", text: openedText(tr, p.opened, p.tunnelCount ?? p.opened.tunnels.length) };
  })();

  const vendorLabel = focusedPane?.fingerprint && focusedPane.fingerprint.vendor !== "unknown" && live
    ? fingerprintText(tr, focusedPane.fingerprint, !!focusedPane.forcedVendor) : null;

  return (
    <DialogsProvider onVaultChanged={refreshVault}>
      <div className="flex h-full flex-col">
        {/* Cabecera: logo, conexión rápida y buscador de sesiones. */}
        <header className="flex h-12 shrink-0 items-center gap-3 border-b border-ink-800/80 bg-ink-900 px-3">
          <div className="flex shrink-0 items-center gap-2">
            <Logo size={22} />
            <span className="text-[14px] font-semibold tracking-tight text-ink-50">TermX</span>
            {license && (
              <button onClick={() => setSettings("license")} title={tr("actions.license")} data-testid="license-toggle"
                className="relative rounded-md px-1 py-0.5 hover:bg-ink-800">
                <span className={`rounded px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide ${TIER_STYLE[license.tier]}`}>
                  {tr(`license.tier.${license.tier}`)}
                </span>
                {update && <span className="absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-brand-400" title={tr("updates.available", { version: update.version })} />}
              </button>
            )}
            {edition()?.edition === "lite" && (
              <span data-testid="edition-badge" className="rounded bg-brand-500/15 px-1.5 py-px text-[10px] font-semibold uppercase tracking-wide text-brand-300">Lite</span>
            )}
            {edition()?.portable && (
              <span data-testid="portable-badge" title={tr("edition.portableTitle", { dir: edition()!.dir })}
                className="rounded border border-ink-700 px-1.5 py-px text-[10px] font-medium text-ink-400">{tr("edition.portable")}</span>
            )}
          </div>
          <div className="flex min-w-0 flex-1 justify-center">
            <label className="flex w-full max-w-[28rem] items-center gap-2 rounded-md border border-ink-700/70 bg-ink-950/50 px-2.5 py-1.5 text-xs text-ink-500 transition-colors focus-within:border-brand-500 hover:border-ink-600">
              <SquareTerminal size={14} aria-hidden />
              <input value={quick} onChange={(e) => setQuick(e.target.value)} aria-label={tr("ui.quickConnect")} data-testid="quick-connect"
                placeholder={tr("ui.quickPh")} spellCheck={false}
                onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); submitQuick(); } if (e.key === "Escape") setQuick(""); }}
                className="min-w-0 flex-1 bg-transparent font-mono text-[12.5px] text-ink-100 outline-none placeholder:font-sans placeholder:text-ink-500" />
            </label>
          </div>
          <button onClick={() => setFinder("")} title={`${tr("finder.title")} (${shortcutHint("finder")})`} data-testid="finder-open"
            className="flex shrink-0 items-center gap-2 rounded-md px-2.5 py-1.5 text-xs text-ink-300 transition-colors hover:bg-ink-800 hover:text-ink-100">
            <Search size={14} aria-hidden />{tr("ui.search")}
            <kbd className="rounded border border-ink-700 bg-ink-800/80 px-1.5 py-px font-sans text-[10px] text-ink-400">{shortcutHint("finder")}</kbd>
          </button>
        </header>

        {/* Barra de herramientas compacta. */}
        <div role="toolbar" aria-label={tr("ui.toolbar")} className="flex h-10 shrink-0 items-center gap-0.5 overflow-x-auto border-b border-ink-800/80 bg-ink-900 px-2">
          {tools.filter((b) => !b.hidden).map((b) => (
            <span key={b.id} className="flex items-center">
              {b.sep && <span aria-hidden className="mx-1.5 h-5 w-px bg-ink-700/80" />}
              <button onClick={b.run} title={b.tip} aria-pressed={b.pressed} disabled={b.disabled} data-tool={b.id}
                className={`flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-[13px] transition-colors disabled:pointer-events-none disabled:opacity-40 ${b.pressed ? (b.id === "log" ? "bg-red-500/15 text-red-300" : "bg-brand-500/15 text-brand-200") : "text-ink-200 hover:bg-ink-800 hover:text-ink-50"}`}>
                <b.icon size={15} aria-hidden />{b.label}
              </button>
            </span>
          ))}
        </div>

        <div className="flex min-h-0 flex-1">
          {/* Barra de actividades (estilo VS Code): cambia el contenido de la barra lateral. */}
          <nav aria-label={tr("ui.activity")} className="flex w-12 shrink-0 flex-col items-center gap-1 border-r border-ink-800/80 bg-ink-900 py-2">
            {rail.map((r) => {
              const on = shownView === r.id && ui.sidebarOpen;
              return (
                <button key={r.id} onClick={() => showView(r.id)} aria-label={r.label} aria-pressed={on} data-view={r.id}
                  title={r.hint ? `${r.label} (${r.hint})` : r.label}
                  className={`relative grid h-10 w-10 place-items-center rounded-lg transition-colors ${on ? "bg-ink-800 text-ink-50" : "text-ink-500 hover:bg-ink-800/60 hover:text-ink-200"}`}>
                  {on && <span aria-hidden className="absolute -left-1 top-2 h-6 w-0.5 rounded-full bg-brand-500" />}
                  <r.icon size={19} aria-hidden />
                  {r.id === "copilot" && <span className={`absolute bottom-2 right-2 h-1.5 w-1.5 rounded-full ${ai?.enabled ? "bg-emerald-400" : ai?.starting ? "animate-pulse bg-brand-400" : "bg-ink-600"}`} />}
                </button>
              );
            })}
            <span className="flex-1" />
            <button onClick={() => setSettings("vault")} aria-label={unlocked ? tr("app.vaultOpen") : tr("app.vaultLocked")}
              title={unlocked ? tr("app.vaultOpen") : tr("app.vaultLocked")} data-testid="vault-toggle"
              className={`grid h-10 w-10 place-items-center rounded-lg transition-colors hover:bg-ink-800/60 ${unlocked ? "text-emerald-400" : "text-ink-500 hover:text-ink-200"}`}>
              {unlocked ? <LockOpen size={18} aria-hidden /> : <Lock size={18} aria-hidden />}
            </button>
            <button onClick={() => setSettings("general")} aria-label={tr("settings.title")} title={`${tr("settings.title")} (${shortcutHint("settings")})`}
              data-testid="settings-open"
              className="grid h-10 w-10 place-items-center rounded-lg text-ink-500 transition-colors hover:bg-ink-800/60 hover:text-ink-200">
              <Settings size={19} aria-hidden />
            </button>
          </nav>

          {ui.sidebarOpen && (
            <aside aria-label={tr("ui.sidebar")} data-testid="sidebar" data-view={shownView}
              className="relative flex shrink-0 flex-col border-r border-ink-800/80 bg-ink-900"
              // SFTP y copiloto necesitan más ancho que el árbol (columnas, respuestas).
              style={{ width: shownView === "copilot" ? Math.max(ui.sidebarWidth, 380) : ui.sidebarWidth }}>
              {shownView === "sessions" && (
                <SessionTree nodes={nodes} status={status} vendors={vendors} onConnect={(id) => void connectProfile(id)}
                  onConnectAll={(ids, multi) => void connectAll(ids, multi)}
                  onOpenSplit={(id) => void openInSplit(id)}
                  onOpenSftp={hasCap("sftp") ? (id) => { void connectProfile(id); setDock("sftp"); } : undefined} onEdit={setEditing} onChanged={refreshNodes} onNotice={setNotice}
                  onImport={(f) => setImporting({ base: f })} onDeleted={closeSessionsOf} />
              )}
              {shownView === "snippets" && (
                <>
                  <SideHeader title={tr("snippets.title")} onClose={() => setUi({ sidebarOpen: false })} />
                  <SnippetList snippets={snippets} vendor={vendor} canSend={!!live} multi={mirrorIds.length > 0}
                    onSend={sendSnippet} onEdit={setEditingSnippet} />
                </>
              )}
              {shownView === "copilot" && (ai?.enabled ? (
                <Suspense fallback={null}>
                  <CopilotPanel model={ai.model} explainRequest={explainReq}
                    session={live && focusedPane ? { id: live.id, name: focusedPane.name, fingerprint: focusedPane.fingerprint } : null}
                    onOpenSettings={() => setSettings("ai")}
                    onClose={() => { setUi({ sidebarOpen: false }); setExplainReq(0); }} />
                </Suspense>
              ) : (
                <>
                  <SideHeader title={tr("ai.copilot")} onClose={() => setUi({ sidebarOpen: false })} />
                  <CopilotOff onSettings={() => setSettings("ai")} />
                </>
              ))}
              <div onMouseDown={startResize} onDoubleClick={() => setUi({ sidebarWidth: UI_DEFAULTS.sidebarWidth })} aria-hidden data-testid="sidebar-resize"
                className="absolute -right-[3px] top-0 z-10 h-full w-1.5 cursor-col-resize transition-colors hover:bg-brand-500/60" />
            </aside>
          )}

          <div className="flex min-w-0 flex-1 flex-col">
            <nav role="tablist" aria-label={tr("ui.tabs")} className="flex h-10 shrink-0 items-end gap-0.5 overflow-x-auto border-b border-ink-800/80 bg-ink-900 px-1.5 text-[13px]">
              {tabs.map((t) => {
                const on = active === t.key;
                const p = t.kind === "term" ? (t.panes.find((x) => x.key === t.focus) ?? t.panes[0]) : null;
                const accent = t.kind === "term" ? tabAccent(t) : null;
                const badge = p?.fingerprint && p.fingerprint.vendor !== "unknown" && !p.closed ? VENDOR_BADGES[p.fingerprint.vendor] : undefined;
                const broadcast = p && mirrorIds.length > 0 && multiTargets.includes(p.key);
                return (
                  <div key={t.key} role="tab" aria-selected={on} data-testid="tab" data-kind={t.kind}
                    className={`group relative flex h-9 shrink-0 items-center gap-2 rounded-t-md px-3 transition-colors ${on ? "bg-ink-950 text-ink-50 shadow-[inset_0_2px_0_var(--color-brand-500)]" : "text-ink-400 hover:bg-ink-800/60 hover:text-ink-200"}`}
                    style={{ borderBottom: accent ? `2px solid ${accent}` : undefined, backgroundColor: accent && !on ? `${accent}14` : undefined }}
                    onContextMenu={(e) => {
                      if (!p?.opened || p.closed || t.kind !== "term") return;
                      e.preventDefault();
                      setVendorMenu({ x: e.clientX, y: e.clientY, tabKey: t.key, paneKey: p.key });
                    }}>
                    <button onClick={() => setActive(t.key)}
                      title={p ? [p.fingerprint && fingerprintText(tr, p.fingerprint, !!p.forcedVendor),
                        p.closed ?? (p.opened ? openedText(tr, p.opened, p.tunnelCount) : p.name)].filter(Boolean).join("\n") : tabTitle(t)}
                      className="flex max-w-xs items-center gap-2 truncate">
                      {t.kind === "term" && p && (
                        <span data-dot={p.connecting ? "wait" : p.closed ? "down" : "up"}
                          className={`h-2 w-2 shrink-0 rounded-full ${p.connecting ? "animate-pulse bg-brand-400" : p.closed ? "bg-red-500" : "bg-emerald-400"}`}
                          title={p.connecting ? tr("ui.connecting") : p.closed ? tr("tree.status.down") : tr("tree.status.up")} />
                      )}
                      {t.kind === "connect" && <Plug size={13} aria-hidden className="shrink-0 text-ink-400" />}
                      {t.kind === "xfer" && <FolderSync size={13} aria-hidden className={`shrink-0 ${t.connectedTo ? "text-emerald-400" : "text-ink-400"}`} />}
                      {broadcast && <Layers size={12} aria-hidden className="shrink-0 text-amber-400" />}
                      <span className={`truncate ${p?.closed ? "opacity-70" : ""}`}>{tabTitle(t)}</span>
                      {badge && <span className="shrink-0 text-[10px] font-semibold" style={{ color: badge.color }}>{badge.short}</span>}
                    </button>
                    <button onClick={(e) => {
                        if (t.kind === "term" && t.panes.length > 1) {
                          const r = e.currentTarget.getBoundingClientRect();
                          setCloseMenu({ x: r.left, y: r.bottom + 4, tabKey: t.key, n: t.panes.filter((x) => !x.empty).length });
                        } else closeTab(t.key);
                      }} aria-label={tr("app.closeTab")} data-testid="tab-close" title={`${tr("app.closeTab")} (${shortcutHint("closePane")})`}
                      className={`grid h-5 w-5 place-items-center rounded text-ink-500 transition hover:bg-ink-700 hover:text-ink-100 ${on ? "" : "opacity-0 group-hover:opacity-100"}`}>
                      <X size={13} aria-hidden />
                    </button>
                  </div>
                );
              })}
              <button onClick={openNewTab} aria-label={tr("ui.newTab")} data-testid="new-tab"
                title={`${tr("ui.newTab")}: ${tr(`newtab.mode.${newTab.mode}`)} (${shortcutHint("newTab")})`}
                className="mb-1 ml-0.5 grid h-7 w-7 shrink-0 place-items-center rounded-md text-ink-400 transition-colors hover:bg-ink-800 hover:text-ink-100">
                <Plus size={16} aria-hidden />
              </button>
            </nav>

            {multiOpen && (
              <MultiExecBar sessions={liveSessions} targets={multiTargets.filter((k) => liveSessions.some((s) => s.key === k))}
                onTargets={setMultiTargets} mirror={mirror && canMultiExec} onMirror={setMirror} onNotice={setNotice}
                allowed={canMultiExec} onUpgrade={() => setSettings("license")}
                onClose={() => { setMultiOpen(false); setMirror(false); }} />
            )}

            <div className="flex min-h-0 flex-1">
              <main ref={mainRef} className="relative min-h-0 min-w-0 flex-1 bg-ink-950">
                {tabs.length === 0 && (
                  <div className="grid h-full place-items-center" data-testid="empty">
                    <div className="max-w-sm text-center">
                      <Logo size={40} />
                      <h2 className="mt-4 text-[15px] font-semibold text-ink-100">{tr("ui.emptyTitle")}</h2>
                      <p className="mt-1.5 text-[13px] leading-relaxed text-ink-500">{tr("ui.emptyText")}</p>
                      <div className="mt-5 flex justify-center gap-2">
                        <button onClick={openNewTab} className="inline-flex items-center gap-1.5 rounded-md bg-brand-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-brand-500" data-testid="empty-newtab">
                          <Plus size={15} aria-hidden />{tr("ui.newTab")}</button>
                        <button onClick={() => openConnect(undefined, true)} className="inline-flex items-center gap-1.5 rounded-md bg-ink-800 px-3 py-1.5 text-sm font-medium text-ink-100 hover:bg-ink-700" data-testid="empty-connect">
                          <Plug size={15} aria-hidden />{tr("ui.newConnection")}</button>
                      </div>
                    </div>
                  </div>
                )}
                {tabs.map((t) => {
                  const on = active === t.key;
                  if (t.kind === "connect") {
                    return (
                      <div key={t.key} className={`h-full w-full ${on ? "block" : "hidden"}`}>
                        {newTab.mode === "command" && !t.asForm ? (
                          <CommandLauncher nodes={nodes}
                            onConnect={(target, title, keepOpen) => openTab(newPane(target, title, { autoName: true }), !keepOpen, keepOpen ? undefined : t.key)}
                            onConnectProfile={(id, keepOpen) => void connectProfile(id, keepOpen, keepOpen ? undefined : t.key)}
                            onOpenForm={(command) => setTabs((ts) => ts.map((x) => (x.key === t.key ? { ...x, kind: "connect", command, asForm: true } : x)))}
                            onOpenLocal={() => void openLocal(t.key)}
                            onSettings={() => setSettings("newtab")} />
                        ) : (
                          <ConnectForm key={t.command ?? ""} nodes={nodes} initialCommand={t.command}
                            onConnect={(target, title, keepOpen) => openTab(newPane(target, title, { autoName: true }), !keepOpen, keepOpen ? undefined : t.key)}
                            onConnectProfile={(id, keepOpen, password) => void connectProfile(id, keepOpen, keepOpen ? undefined : t.key, password)}
                            onSaved={refreshNodes}
                            onOpenLocal={() => void openLocal(t.key)} onTransfers={() => openTransfers()}
                            onSettings={() => setSettings("newtab")} />
                        )}
                      </div>
                    );
                  }
                  if (t.kind === "xfer") {
                    return (
                      <div key={t.key} className={`h-full w-full ${on ? "block" : "hidden"}`}>
                        <TransferTab nodes={nodes} init={t.init} initN={t.initN}
                          onState={(s) => setTabs((ts) => ts.map((x) => (x.key === t.key && x.kind === "xfer" ? { ...x, connectedTo: s.connectedTo } : x)))} />
                      </div>
                    );
                  }
                  return null;
                })}
                {/* Paneles de terminal en una sola capa con clave estable: moverlos entre pestañas
                    o sacarlos de la vista dividida no los vuelve a montar (no reconecta). */}
                {tabs.flatMap((t) => (t.kind !== "term" ? [] : t.panes.map((p, i) => {
                  const on = active === t.key;
                  const r = paneRects(t.panes.length, t.dir, t.cols, t.rows)[i];
                  const isDragged = paneDrag?.on && paneDrag.key === p.key;
                  const isTarget = paneDrag?.on && paneDrag.over === p.key && paneDrag.key !== p.key;
                  const split_ = t.panes.length > 1;
                  const focused = t.focus === p.key;
                  const focus = () => setTabs((ts) => ts.map((x) => (x.key === t.key && x.kind === "term" ? { ...x, focus: p.key } : x)));
                  const vendorName = p.fingerprint && p.fingerprint.vendor !== "unknown" ? VENDOR_NAMES[p.fingerprint.vendor] : "";
                  return (
                    <div key={p.key} data-testid="pane" data-empty={p.empty ? "1" : undefined} data-pane-key={p.key} data-tab-key={t.key}
                      className={`absolute flex-col ${on ? "flex" : "hidden"} ${r.l > 0 ? "border-l border-ink-800" : ""} ${r.t > 0 ? "border-t border-ink-800" : ""} ${isDragged ? "opacity-40" : ""} ${isTarget ? "z-10 outline outline-2 -outline-offset-2 outline-brand-500" : ""}`}
                      style={{ left: `${r.l}%`, top: `${r.t}%`, width: `${r.w}%`, height: `${r.h}%` }}>
                      {split_ && (
                        <div onMouseDown={(e) => { focus(); if (!(e.target as HTMLElement).closest("button")) startPaneDrag(e, t.key, p.key); }}
                          data-testid="pane-header" title={tr("split.dragTip")}
                          className={`flex h-[26px] shrink-0 cursor-grab items-center gap-2 border-b border-ink-800 bg-ink-900 pl-2.5 pr-1 text-xs active:cursor-grabbing ${focused ? "text-ink-100 shadow-[inset_0_2px_0_var(--color-brand-500)]" : "text-ink-400"}`}>
                          <span className={`h-2 w-2 shrink-0 rounded-full ${p.empty ? "border border-ink-500" : p.connecting ? "animate-pulse bg-brand-400" : p.closed ? "bg-red-500" : "bg-emerald-400"}`} />
                          <span className="min-w-0 truncate font-medium">{p.empty ? tr("split.empty") : (p.fingerprint?.hostname ?? p.name)}</span>
                          {vendorName && !p.closed && <span className="shrink-0 text-[11px] text-ink-500">{vendorName}</span>}
                          <span className="flex-1" />
                          {!p.empty && (
                            <button onClick={() => detachPane(t.key, p.key)} title={tr("split.detach")} aria-label={tr("split.detach")} data-testid="pane-detach"
                              className="grid h-5 w-5 place-items-center rounded text-ink-500 hover:bg-ink-800 hover:text-ink-100"><SquareArrowOutUpRight size={12} aria-hidden /></button>
                          )}
                          <button onClick={() => closePane(t.key, p.key)} title={tr("split.closePane")} aria-label={tr("split.closePane")} data-testid="pane-close"
                            className="grid h-5 w-5 place-items-center rounded text-ink-500 hover:bg-ink-800 hover:text-ink-100"><X size={13} aria-hidden /></button>
                        </div>
                      )}
                      <div className="relative flex min-h-0 flex-1" onMouseDown={p.empty ? focus : undefined}>
                        {p.empty ? (
                          <PanePicker
                            open={termPanes.filter((x) => !x.empty && !t.panes.includes(x)).map((x) => ({ key: x.key, name: x.fingerprint?.hostname ?? x.name, up: !x.closed, host: paneHost(x) }))}
                            onMove={(k) => fillPane(t.key, p.key, k)} />
                        ) : (
                          <TerminalPane key={p.epoch} target={p.target} name={p.fingerprint?.hostname ?? p.name} host={paneHost(p)} autoReconnect={p.autoReconnect}
                            active={on} focused={focused}
                            onFocus={focus}
                            onState={(patch) => onPaneState(t.key, p, patch)}
                            onShortcut={(e) => matchShortcut(e, true) !== null}
                            mirror={mirrorIds.length > 0 && multiTargets.includes(p.key) ? mirrorWrite : undefined}
                            intercept={p.target.kind === "local" && newTab.intercept ? localIntercept : undefined} />
                        )}
                      </div>
                    </div>
                  );
                })))}
                {activeTerm && activeTerm.panes.length > 1 && paneDividers(activeTerm.panes.length, activeTerm.dir, activeTerm.cols, activeTerm.rows).map((d) => (
                  <div key={`${d.axis}${d.i}`} data-testid="pane-divider" data-axis={d.axis} aria-hidden
                    title={tr("split.resizeTip")}
                    onMouseDown={(e) => startDividerDrag(e, activeTerm, d.axis, d.i)}
                    onDoubleClick={() => setTabs((ts) => ts.map((x) => (x.key === activeTerm.key && x.kind === "term" ? { ...x, [d.axis]: undefined } : x)))}
                    className={`absolute z-20 transition-colors hover:bg-brand-500/60 ${d.axis === "cols" ? "w-1.5 -translate-x-1/2 cursor-col-resize" : "h-1.5 -translate-y-1/2 cursor-row-resize"}`}
                    style={d.axis === "cols"
                      ? { left: `${d.pos}%`, top: `${d.from}%`, height: `${d.to - d.from}%` }
                      : { top: `${d.pos}%`, left: `${d.from}%`, width: `${d.to - d.from}%` }} />
                ))}
                {ai?.enabled && live && (
                  <button onClick={explainError} data-testid="explain-float"
                    className="absolute right-4 top-3 z-10 flex items-center gap-1.5 rounded-full border border-brand-500/40 bg-ink-900/90 px-3 py-1 text-xs text-brand-200 shadow-lg shadow-black/40 backdrop-blur transition-colors hover:bg-brand-600 hover:text-white">
                    <Sparkles size={13} aria-hidden />{tr("ui.explainLast")}
                  </button>
                )}
              </main>
            </div>

            {/* Herramientas de la sesión: franja bajo la terminal y panel de 250 px (como el panel de VS Code). */}
            {activeTerm && (
              <div role="toolbar" aria-label={tr("ui.sessionTools")} data-testid="session-tools"
                className="flex h-[30px] shrink-0 items-center gap-0.5 border-t border-ink-800/80 bg-ink-900 px-1.5">
                {([
                  ...(sftpOk ? [{ id: "sftp" as Dock, label: "SFTP", tip: tr("ui.sftpTip"), icon: FolderLock, hint: shortcutHint("sftp") }] : []),
                  { id: "scripts" as Dock, label: tr("scripts.title"), tip: tr("ui.scriptsTip"), icon: FileCode2, hint: shortcutHint("scripts") },
                ]).map((b) => {
                  const on = shownDock === b.id;
                  return (
                    <button key={b.id} onClick={() => toggleDock(b.id)} aria-pressed={on} title={`${b.tip} (${b.hint})`} data-dock={b.id}
                      className={`flex h-6 items-center gap-1.5 rounded-[5px] px-2.5 text-xs font-medium transition-colors ${on ? "bg-ink-800 text-ink-50 shadow-[inset_0_-2px_0_var(--color-brand-500)]" : "text-ink-300 hover:bg-ink-800/60 hover:text-ink-100"}`}>
                      <b.icon size={14} aria-hidden />{b.label}
                    </button>
                  );
                })}
                <span className="flex-1" />
                {sftpHint && <span className="truncate text-[11px] text-ink-500" data-testid="sftp-hint">{sftpHint}</span>}
                {shownDock && (
                  <button onClick={() => setDock(null)} aria-label={tr("ui.dockClose")} title={tr("ui.dockClose")} data-testid="dock-close"
                    className="grid h-6 w-6 place-items-center rounded-[5px] text-ink-400 transition-colors hover:bg-ink-800 hover:text-ink-100"><ChevronDown size={13} aria-hidden /></button>
                )}
              </div>
            )}
            {shownDock && (
              <div data-testid="dock" data-dock={shownDock} className="relative flex shrink-0 border-t border-ink-800/80 bg-ink-900" style={{ height: dockHeight }}
                onKeyDown={(e) => { if (e.key === "Escape" && !e.defaultPrevented) { e.stopPropagation(); setDock(null); } }}>
                <div onMouseDown={startDockResize} onDoubleClick={() => setUi({ dockHeight: UI_DEFAULTS.dockHeight })} aria-hidden data-testid="dock-resize"
                  className="absolute inset-x-0 -top-[3px] z-10 h-1.5 cursor-row-resize transition-colors hover:bg-brand-500/60" />
                {shownDock === "sftp" && (
                  <SftpPanel sessionId={sshId} notSsh={liveNotSsh} name={focusedPane?.fingerprint?.hostname ?? focusedPane?.name ?? ""}
                    onOpenTransfers={transfersFromPane} />
                )}
                {shownDock === "scripts" && (
                  <ScriptsPanel multi={mirrorIds.length > 0}
                    targets={mirrorIds.length > 0
                      ? liveSessions.filter((x) => mirrorIds.includes(x.sessionId)).map((x) => ({ id: x.sessionId, name: x.name }))
                      : live && focusedPane ? [{ id: live.id, name: focusedPane.fingerprint?.hostname ?? focusedPane.name }] : []}
                    allowed={allows(license, "scripting")} onUpgrade={() => setSettings("license")} />
                )}
              </div>
            )}
          </div>
        </div>

        {/* Barra de estado: conexión, fabricante y REC solo mientras se graba. */}
        <footer className="flex h-7 shrink-0 items-center gap-3 border-t border-ink-800/80 bg-ink-900 px-3 text-xs text-ink-400">
          <span className="flex min-w-0 flex-1 items-center gap-2" data-testid="status">
            {statusLeft.dot && <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${statusLeft.dot === "up" ? "bg-emerald-400" : statusLeft.dot === "down" ? "bg-red-500" : "animate-pulse bg-brand-400"}`} />}
            <span className="truncate">{statusLeft.text}</span>
            {notice && <button onClick={() => setNotice(null)} aria-label={tr("common.close")} className="rounded p-0.5 hover:bg-ink-800 hover:text-ink-100"><X size={12} aria-hidden /></button>}
          </span>
          {vendorLabel && !notice && <span className="shrink-0 truncate text-ink-500" data-testid="status-vendor">{vendorLabel}</span>}
          {sshId !== null && hasCap("tunnels") && (
            <button onClick={() => setTunnelsOpen(true)} title={tr("actions.tunnels")} className="flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 hover:bg-ink-800 hover:text-ink-100">
              <ArrowLeftRight size={12} aria-hidden />{tr("tunnels.title")}{(focusedPane?.tunnelCount ?? live?.tunnels.length ?? 0) > 0 ? ` · ${focusedPane?.tunnelCount ?? live?.tunnels.length}` : ""}
            </button>
          )}
          {recording && (
            <span className="flex shrink-0 items-center gap-1.5 font-semibold text-red-400" title={live?.logPath ?? ""} data-testid="rec">
              <span className="h-2 w-2 animate-pulse rounded-full bg-red-500" />REC log
            </span>
          )}
        </footer>
      </div>

      {editing && (
        <ProfileEditor request={editing} nodes={nodes} onClose={() => setEditing(null)}
          onSaved={() => { setEditing(null); refreshNodes(); }} />
      )}
      {palette && <CommandPalette actions={actions} onConnect={(id) => void connectProfile(id)} onClose={() => setPalette(false)} />}
      {finder !== null && (
        <SessionFinder nodes={nodes} status={status} vendors={vendors} initial={finder}
          onOpen={(id, background) => void connectProfile(id, background)} onClose={() => setFinder(null)} />
      )}
      {tunnelsOpen && (
        <TunnelsPanel sessionId={sshId} notSsh={liveNotSsh} onClose={() => setTunnelsOpen(false)}
          onCount={(n) => { if (activeTerm && focusedPane) updatePane(activeTerm.key, focusedPane.key, { tunnelCount: n }); }} />
      )}
      {editingSnippet !== undefined && (
        <SnippetEditor snippet={editingSnippet} onClose={() => setEditingSnippet(undefined)}
          onSaved={(all) => { setSnippets(all); setEditingSnippet(undefined); }} />
      )}
      {settings !== null && (
        <SettingsDialog initial={settings} onClose={() => setSettings(null)} onVaultChanged={refreshVault}
          onImportSessions={() => { setSettings(null); setImporting({ base: null }); }}
          ai={ai} onAiStatus={onAiStatus} license={license} onLicense={setLicense} update={update} onUpdate={setUpdate} />
      )}
      {importing && (
        <ImportDialog nodes={nodes} base={importing.base} onClose={() => setImporting(null)}
          onDone={(created, updated) => {
            setImporting(null);
            refreshNodes();
            setNotice(tr("import.done", { created, updated }));
          }} />
      )}
      {splitMenu && (
        <div className="fixed inset-0 z-50" onMouseDown={() => setSplitMenu(null)} onContextMenu={(e) => { e.preventDefault(); setSplitMenu(null); }}>
          <div role="menu" data-testid="split-menu" className="absolute min-w-[220px] overflow-hidden rounded-md border border-ink-700 bg-ink-800 py-1 shadow-xl shadow-black/50"
            style={{ left: splitMenu.x, top: splitMenu.y }} onMouseDown={(e) => e.stopPropagation()}>
            {([
              { id: "right", label: tr("actions.splitRight"), keys: shortcutHint("splitRight"), run: () => split("row"), off: (activeTerm?.panes.length ?? 4) >= MAX_PANES },
              { id: "down", label: tr("actions.splitDown"), keys: shortcutHint("splitDown"), run: () => split("col"), off: (activeTerm?.panes.length ?? 4) >= MAX_PANES },
              { id: "grid", label: tr("split.grid"), run: grid2x2, off: !activeTerm },
              { id: "unsplit", label: tr("split.unsplit"), run: unsplit, off: (activeTerm?.panes.length ?? 0) < 2, sep: true },
            ] as { id: string; label: string; keys?: string; run: () => void; off: boolean; sep?: boolean }[]).map((it) => (
              <div key={it.id}>
                {it.sep && <div className="my-1 h-px bg-ink-700" role="separator" />}
                <button role="menuitem" disabled={it.off} data-split={it.id} onClick={() => { setSplitMenu(null); it.run(); }}
                  className="group flex h-6 w-full items-center justify-between gap-8 pl-6 pr-3 text-left text-[13px] text-ink-100 hover:bg-brand-600 hover:text-white disabled:text-ink-600 disabled:hover:bg-transparent">
                  <span>{it.label}</span>
                  {it.keys && <kbd className="font-sans text-[11px] text-ink-500 group-hover:text-white/80">{it.keys}</kbd>}
                </button>
              </div>
            ))}
          </div>
        </div>
      )}
      {closeMenu && (
        <div className="fixed inset-0 z-50" onMouseDown={() => setCloseMenu(null)} onContextMenu={(e) => { e.preventDefault(); setCloseMenu(null); }}>
          <div role="menu" data-testid="close-menu" className="absolute min-w-[220px] overflow-hidden rounded-md border border-ink-700 bg-ink-800 py-1 shadow-xl shadow-black/50"
            style={{ left: Math.min(closeMenu.x, window.innerWidth - 240), top: closeMenu.y }} onMouseDown={(e) => e.stopPropagation()}>
            <button role="menuitem" autoFocus data-close="separate" onClick={() => { setCloseMenu(null); unsplit(closeMenu.tabKey, true); }}
              className="flex h-6 w-full items-center pl-6 pr-3 text-left text-[13px] font-semibold text-ink-100 hover:bg-brand-600 hover:text-white focus:bg-brand-600 focus:text-white focus:outline-none">
              {tr("split.separate")}
            </button>
            <button role="menuitem" data-close="all" onClick={() => { setCloseMenu(null); closeTab(closeMenu.tabKey); }}
              className="flex h-6 w-full items-center pl-6 pr-3 text-left text-[13px] text-ink-100 hover:bg-brand-600 hover:text-white focus:bg-brand-600 focus:text-white focus:outline-none">
              {tr("split.closeAll", { n: closeMenu.n })}
            </button>
          </div>
        </div>
      )}
      {vendorMenu && (() => {
        const pane = termPanes.find((p) => p.key === vendorMenu.paneKey);
        return pane ? (
          <VendorMenu x={vendorMenu.x} y={vendorMenu.y} current={pane.forcedVendor ?? null}
            onPick={(v) => setVendor(vendorMenu.tabKey, vendorMenu.paneKey, v)} onClose={() => setVendorMenu(null)} />
        ) : null;
      })()}
      <HostKeyDialog />
      <AuthPromptDialog />
    </DialogsProvider>
  );
}

/** Icono de grabar (círculo con punto), como el REC de la barra de estado. */
function CircleRec(props: { size?: number; className?: string; "aria-hidden"?: boolean }) {
  const s = props.size ?? 15;
  return (
    <svg width={s} height={s} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} aria-hidden className={props.className}>
      <circle cx="12" cy="12" r="9" /><circle cx="12" cy="12" r="3.5" fill="currentColor" stroke="none" />
    </svg>
  );
}

function SideHeader({ title, onClose, children }: { title: string; onClose: () => void; children?: ReactNode }) {
  const t = useI18n().t;
  return (
    <div className="flex h-10 shrink-0 items-center justify-between pl-4 pr-2 text-[11px] font-semibold uppercase tracking-wider text-ink-500">
      <span>{title}</span>
      <span className="flex items-center gap-0.5">
        {children}
        <button onClick={onClose} aria-label={t("ui.collapse")} title={t("ui.collapse")}
          className="grid h-7 w-7 place-items-center rounded-md transition-colors hover:bg-ink-800 hover:text-ink-200"><X size={14} aria-hidden /></button>
      </span>
    </div>
  );
}

/** Copiloto apagado: qué hace y cómo encenderlo (Ajustes › IA local). */
function CopilotOff({ onSettings }: { onSettings: () => void }) {
  const t = useI18n().t;
  return (
    <div className="space-y-3 px-4 pb-4 text-[13px]" data-testid="copilot-off">
      <div className="flex items-center gap-2 font-semibold text-ink-100"><Sparkles size={15} aria-hidden className="text-brand-300" />{t("ui.aiOffTitle")}</div>
      <p className="text-ink-400">{t("ui.aiOffText")}</p>
      <ul className="list-disc space-y-1 pl-4 text-xs text-ink-400">
        <li>{t("ui.aiB1")}</li><li>{t("ui.aiB2")}</li><li>{t("ui.aiB3")}</li>
      </ul>
      <button onClick={onSettings} className="w-full rounded-md bg-brand-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-brand-500" data-testid="copilot-turn-on">
        {t("ui.aiTurnOn")}
      </button>
    </div>
  );
}
