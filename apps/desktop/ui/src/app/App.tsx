import { useCallback, useState } from "react";
import { ConnectForm, type ConnectTarget } from "../features/sessions/ConnectForm";
import { TerminalTab } from "../features/terminal/TerminalTab";

interface Tab {
  key: number;
  target: ConnectTarget;
  title: string;
  info?: string;
  closed?: string;
}

let nextKey = 1;

export function App() {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState<number | null>(null);

  const update = useCallback(
    (key: number, patch: Partial<Tab>) =>
      setTabs((ts) => ts.map((t) => (t.key === key ? { ...t, ...patch } : t))),
    [],
  );

  const connect = (target: ConnectTarget) => {
    const key = nextKey++;
    setTabs((ts) => [...ts, { key, target, title: `${target.user}@${target.host}` }]);
    setActive(key);
  };

  const close = (key: number) => {
    setTabs((ts) => ts.filter((t) => t.key !== key));
    setActive((a) => (a === key ? null : a));
  };

  return (
    <div className="flex h-full flex-col">
      <nav className="flex items-center gap-1 border-b border-neutral-800 bg-neutral-900 px-2 text-sm">
        {tabs.map((t) => (
          <div key={t.key}
            className={`flex items-center gap-2 rounded-t px-3 py-1.5 ${active === t.key ? "bg-neutral-950" : "text-neutral-400"}`}>
            <button onClick={() => setActive(t.key)} title={t.closed ?? t.info ?? t.title}
              className={`max-w-xs truncate ${t.closed ? "line-through" : ""}`}>
              {t.title}
            </button>
            <button onClick={() => close(t.key)} aria-label="Cerrar pestaña"
              className="text-neutral-500 hover:text-neutral-200">×</button>
          </div>
        ))}
        <button onClick={() => setActive(null)} aria-label="Nueva sesión"
          className={`px-3 py-1.5 ${active === null ? "text-sky-400" : "text-neutral-400"}`}>+</button>
      </nav>
      <main className="relative min-h-0 flex-1">
        {active === null && <ConnectForm onConnect={connect} />}
        {tabs.map((t) => (
          <TerminalTab key={t.key} target={t.target} active={active === t.key}
            onOpened={(info) => update(t.key, { info })}
            onStatus={(title) => update(t.key, { title })}
            onClosed={(closed) => update(t.key, { closed })} />
        ))}
      </main>
    </div>
  );
}
