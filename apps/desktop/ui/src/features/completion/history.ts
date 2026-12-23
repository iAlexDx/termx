// Copia en memoria del historial (el archivo lo lleva Rust). Una para todas las terminales.
import { historyAdd, historyClear, historyList, historyRemove, type HistoryEntry, type NewHistoryEntry } from "../../ipc/history.ts";

let entries: HistoryEntry[] = [];
let loading: Promise<void> | null = null;

const same = (a: NewHistoryEntry, b: NewHistoryEntry) => a.cmd === b.cmd && a.host === b.host && a.config === b.config;

export const commandHistory = {
  /** Se lee la primera vez que se escribe en una terminal con el autocompletado encendido. */
  load(): Promise<void> {
    loading ??= historyList().then(
      (list) => { entries = [...list, ...entries.filter((e) => !list.some((x) => same(x, e)))]; },
      () => { loading = null; },
    );
    return loading;
  },
  /** Del más antiguo al más reciente. */
  entries: (): readonly HistoryEntry[] => entries,
  async add(entry: NewHistoryEntry) {
    const saved = await historyAdd(entry).catch(() => null);
    if (saved) entries = [...entries.filter((e) => !same(e, saved)), saved];
  },
  async remove(cmd: string) {
    entries = entries.filter((e) => e.cmd !== cmd);
    await historyRemove(cmd).catch(() => {});
  },
  async clear() {
    await historyClear();
    entries = [];
  },
};
