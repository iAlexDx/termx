// Barra de snippets: comandos guardados que se escriben en el panel activo con un clic.
// Se filtran por el fabricante que detectó el fingerprint de ese panel.
import { useState, type FormEvent } from "react";
import { Label, Modal, btn, btnDanger, btnPrimary, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import { appliesTo, snippetDelete, snippetSave, type Snippet, type SnippetInput } from "../../ipc/snippets";
import { VENDOR_NAMES } from "../../app/vendors";
import { useDialogs } from "../dialogs/Dialogs";
import { useT } from "../../i18n";
import { errorText } from "../../i18n/errors";

interface BarProps {
  snippets: Snippet[];
  /** Fabricante del panel enfocado (fingerprint), si lo hay. */
  vendor?: string;
  /** `false` si no hay sesión conectada en el panel enfocado. */
  canSend: boolean;
  onSend: (s: Snippet) => void;
  onEdit: (s: Snippet | null) => void;
}

export function SnippetBar({ snippets, vendor, canSend, onSend, onEdit }: BarProps) {
  const t = useT();
  const shown = snippets.filter((s) => appliesTo(s, vendor));
  return (
    <div className="flex items-center gap-1 overflow-x-auto border-t border-ink-800/80 bg-ink-900 px-3 py-1.5 text-xs"
      aria-label={t("snippets.title")} data-testid="snippet-bar">
      <span className="mr-1.5 shrink-0 text-[11px] font-semibold uppercase tracking-wider text-ink-500">{t("snippets.title")}</span>
      {snippets.length === 0 && <span className="shrink-0 text-ink-500">{t("snippets.empty")}</span>}
      {shown.map((s) => (
        <button key={s.id} disabled={!canSend}
          title={`${s.text}\n\n${canSend ? t("snippets.tip") : t("snippets.noSession")}`}
          onClick={() => onSend(s)}
          onContextMenu={(e) => { e.preventDefault(); onEdit(s); }}
          className="shrink-0 rounded-full border border-ink-700/80 bg-ink-800/50 px-2.5 py-0.5 text-ink-200 transition-colors hover:border-brand-500/70 hover:bg-brand-500/10 hover:text-ink-50 disabled:opacity-50">
          {s.name}
        </button>
      ))}
      <button onClick={() => onEdit(null)} className="shrink-0 rounded-full px-2 py-0.5 text-ink-500 transition-colors hover:bg-ink-800 hover:text-ink-200">
        {t("snippets.add")}
      </button>
    </div>
  );
}

/**
 * Snippets en la barra lateral: tarjetas con el comando y "Enviar". Por defecto solo los del
 * fabricante de la pestaña (o los que valen para todos); clic derecho o el lápiz editan.
 */
export function SnippetList({ snippets, vendor, canSend, multi, onSend, onEdit }: BarProps & { multi: boolean }) {
  const t = useT();
  const [onlyVendor, setOnlyVendor] = useState(true);
  const shown = onlyVendor ? snippets.filter((s) => appliesTo(s, vendor)) : snippets;
  const chip = (on: boolean) => `rounded-full px-2.5 py-0.5 text-xs transition-colors ${on ? "bg-brand-500/15 text-brand-200 ring-1 ring-inset ring-brand-500/40" : "text-ink-400 ring-1 ring-inset ring-ink-700 hover:text-ink-200"}`;
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="snippet-list">
      <div role="group" aria-label={t("snippets.filter")} className="flex shrink-0 items-center gap-1.5 px-3 pb-2">
        <button aria-pressed={onlyVendor} className={chip(onlyVendor)} onClick={() => setOnlyVendor(true)}>
          {vendor ? t("snippets.forVendor", { name: VENDOR_NAMES[vendor] ?? vendor }) : t("snippets.forThis")}
        </button>
        <button aria-pressed={!onlyVendor} className={chip(!onlyVendor)} onClick={() => setOnlyVendor(false)}>{t("snippets.all")}</button>
      </div>
      <div className="min-h-0 flex-1 space-y-2 overflow-auto px-3 pb-3">
        {snippets.length === 0 && <p className="rounded-lg border border-dashed border-ink-700/80 px-3 py-4 text-xs text-ink-500">{t("snippets.empty")}</p>}
        {snippets.length > 0 && shown.length === 0 && <p className="px-1 py-2 text-xs text-ink-500">{t("snippets.noneForVendor")}</p>}
        {shown.map((s) => (
          <div key={s.id} onContextMenu={(e) => { e.preventDefault(); onEdit(s); }}
            className="group rounded-lg border border-ink-800 bg-ink-950/40 p-2.5 transition-colors hover:border-ink-700">
            <div className="flex items-center gap-2">
              <span className="min-w-0 flex-1 truncate text-[13px] font-medium text-ink-100">{s.name}</span>
              {s.vendors.length > 0 && <span className="shrink-0 text-[10.5px] text-ink-500">{s.vendors.map((v) => VENDOR_NAMES[v] ?? v).join(", ")}</span>}
            </div>
            <code className="mt-1.5 block max-h-16 overflow-hidden whitespace-pre-wrap break-all rounded bg-ink-950 px-2 py-1 font-mono text-[11.5px] text-ink-300">{s.text}</code>
            <div className="mt-2 flex items-center justify-end gap-1.5">
              <button onClick={() => onEdit(s)} className="rounded-md px-2 py-0.5 text-xs text-ink-500 opacity-0 transition hover:bg-ink-800 hover:text-ink-200 group-hover:opacity-100">
                {t("snippets.edit")}
              </button>
              <button disabled={!canSend} onClick={() => onSend(s)} title={canSend ? t("snippets.tip") : t("snippets.noSession")}
                className="rounded-md bg-brand-600 px-2.5 py-0.5 text-xs font-medium text-white transition-colors hover:bg-brand-500 disabled:opacity-40">
                {multi ? t("snippets.sendAll") : t("snippets.send")}
              </button>
            </div>
          </div>
        ))}
      </div>
      <div className="shrink-0 border-t border-ink-800/80 p-2">
        <button onClick={() => onEdit(null)} className="w-full rounded-md px-2 py-1.5 text-left text-xs text-ink-400 transition-colors hover:bg-ink-800 hover:text-ink-100">
          {t("snippets.add")}
        </button>
      </div>
    </div>
  );
}

interface EditorProps {
  /** `null` = nuevo. */
  snippet: Snippet | null;
  onClose: () => void;
  onSaved: (all: Snippet[]) => void;
}

export function SnippetEditor({ snippet, onClose, onSaved }: EditorProps) {
  const t = useT();
  const dialogs = useDialogs();
  const [form, setForm] = useState<SnippetInput>(
    snippet ? { name: snippet.name, text: snippet.text, sendEnter: snippet.sendEnter, vendors: snippet.vendors }
      : { name: "", text: "", sendEnter: true, vendors: [] },
  );
  const [error, setError] = useState<string | null>(null);
  const set = <K extends keyof SnippetInput>(k: K, v: SnippetInput[K]) => setForm((f) => ({ ...f, [k]: v }));
  const toggleVendor = (v: string) =>
    set("vendors", form.vendors.includes(v) ? form.vendors.filter((x) => x !== v) : [...form.vendors, v]);

  const save = async (e: FormEvent) => {
    e.preventDefault();
    try {
      onSaved(await snippetSave(snippet?.id ?? null, form));
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    }
  };

  const remove = async () => {
    if (!snippet || !(await dialogs.confirm(t("snippets.editTitle"), t("snippets.deleteConfirm", { name: snippet.name })))) return;
    try {
      onSaved(await snippetDelete(snippet.id));
    } catch (err) {
      setError(errorText(t, asCmdError(err)));
    }
  };

  return (
    <Modal title={snippet ? t("snippets.editTitle") : t("snippets.addTitle")} onClose={onClose} wide>
      <form onSubmit={save} className="space-y-3">
        <Label text={t("snippets.name")}>
          <input className={input} required autoFocus value={form.name} onChange={(e) => set("name", e.target.value)} />
        </Label>
        <Label text={t("snippets.text")}>
          <textarea className={`${input} h-32 font-mono`} required spellCheck={false} value={form.text}
            onChange={(e) => set("text", e.target.value)} />
        </Label>
        <label className="flex items-center gap-2 text-sm text-ink-300">
          <input type="checkbox" checked={form.sendEnter} onChange={(e) => set("sendEnter", e.target.checked)} />
          {t("snippets.sendEnter")}
        </label>
        <fieldset className="text-sm">
          <legend className="mb-1 text-ink-400">{t("snippets.vendors")}</legend>
          <div className="flex flex-wrap gap-x-4 gap-y-1">
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={form.vendors.length === 0} onChange={() => set("vendors", [])} />
              {t("snippets.allVendors")}
            </label>
            {Object.entries(VENDOR_NAMES).map(([id, name]) => (
              <label key={id} className="flex items-center gap-1.5">
                <input type="checkbox" checked={form.vendors.includes(id)} onChange={() => toggleVendor(id)} />
                {name}
              </label>
            ))}
          </div>
        </fieldset>
        {error && <p role="alert" className="text-sm text-red-400">{error}</p>}
        <div className="flex justify-between gap-2">
          <span>{snippet && <button type="button" className={btnDanger} onClick={() => void remove()}>{t("common.delete")}</button>}</span>
          <span className="flex gap-2">
            <button type="button" className={btn} onClick={onClose}>{t("common.cancel")}</button>
            <button className={btnPrimary}>{t("common.save")}</button>
          </span>
        </div>
      </form>
    </Modal>
  );
}
