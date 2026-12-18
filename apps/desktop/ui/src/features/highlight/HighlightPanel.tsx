// Resaltado en tiempo real: interruptor general, reglas de serie (encender/apagar) y
// reglas propias. Las reglas se validan y se aplican en Rust (termx-highlight).
import { useEffect, useState, type FormEvent } from "react";
import { Label, Modal, btn, btnPrimary, input } from "../../components/ui";
import { asCmdError } from "../../ipc/error";
import {
  COLORS, COLOR_CSS, highlightCheckPattern, highlightDeleteRule, highlightGet, highlightSaveRule,
  highlightSetEnabled, highlightToggleRule, type HighlightState, type Rule, type RuleInput,
} from "../../ipc/highlight";
import { VENDOR_IDS, VENDOR_NAMES } from "../../app/vendors";
import { useDialogs } from "../dialogs/Dialogs";
import { useT, type MessageKey } from "../../i18n";
import { errorText } from "../../i18n/errors";

/** Nombre visible: las reglas de serie se traducen por su id. */
function useRuleName() {
  const t = useT();
  return (r: Rule) => (r.builtin ? t(`highlight.rules.${r.id.replace("builtin.", "")}` as MessageKey) : r.name);
}

function Swatch({ rule }: { rule: Pick<Rule, "color" | "bold"> }) {
  return (
    <span className="inline-block rounded bg-neutral-950 px-1.5 font-mono text-xs"
      style={{ color: COLOR_CSS[rule.color], fontWeight: rule.bold ? 700 : 400 }}>Aa</span>
  );
}

export function HighlightPanel({ onClose }: { onClose: () => void }) {
  const t = useT();
  const dialogs = useDialogs();
  const ruleName = useRuleName();
  const [state, setState] = useState<HighlightState | null>(null);
  const [editing, setEditing] = useState<Rule | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => { highlightGet().then(setState).catch((e) => setError(errorText(t, asCmdError(e)))); }, [t]);

  const run = async (p: Promise<HighlightState>) => {
    try {
      setState(await p);
      setError(null);
    } catch (e) {
      setError(errorText(t, asCmdError(e)));
    }
  };

  const remove = async (r: Rule) => {
    if (await dialogs.confirm(t("common.delete"), t("highlight.deleteConfirm", { name: r.name }), { danger: true })) {
      await run(highlightDeleteRule(r.id));
    }
  };

  const row = (r: Rule) => (
    <li key={r.id} className="flex items-center gap-2 py-1 text-sm" data-testid={`hl-rule-${r.id}`}>
      <input type="checkbox" checked={r.enabled} disabled={!state?.enabled}
        aria-label={ruleName(r)} onChange={(e) => void run(highlightToggleRule(r.id, e.target.checked))} />
      <Swatch rule={r} />
      <span className={`flex-1 truncate ${r.enabled ? "" : "text-neutral-500"}`} title={r.pattern}>{ruleName(r)}</span>
      {r.vendors.length > 0 && (
        <span className="truncate text-xs text-neutral-500">{r.vendors.map((v) => VENDOR_NAMES[v] ?? v).join(", ")}</span>
      )}
      {!r.builtin && (
        <>
          <button className="text-xs text-neutral-400 hover:text-neutral-100" onClick={() => setEditing(r)}>
            {t("tree.edit")}
          </button>
          <button className="text-xs text-red-400 hover:text-red-300" onClick={() => void remove(r)}>
            {t("common.delete")}
          </button>
        </>
      )}
    </li>
  );

  const custom = state?.rules.filter((r) => !r.builtin) ?? [];
  const builtin = state?.rules.filter((r) => r.builtin) ?? [];

  return (
    <Modal title={t("highlight.title")} onClose={onClose} wide>
      {editing !== undefined ? (
        <RuleEditor rule={editing} onCancel={() => setEditing(undefined)}
          onSave={async (id, input) => {
            try {
              setState(await highlightSaveRule(id, input));
              setEditing(undefined);
              return null;
            } catch (e) {
              return errorText(t, asCmdError(e));
            }
          }} />
      ) : (
        <div className="space-y-4">
          <label className="flex items-center gap-2 text-sm font-medium">
            <input type="checkbox" checked={state?.enabled ?? false} data-testid="hl-enabled"
              onChange={(e) => void run(highlightSetEnabled(e.target.checked))} />
            {t("highlight.enabled")}
          </label>
          <p className="text-xs text-neutral-400">{t("highlight.help")}</p>
          {error && <p className="text-sm text-red-400">{error}</p>}
          <section>
            <div className="mb-1 flex items-center justify-between">
              <h3 className="text-sm font-semibold text-neutral-300">{t("highlight.custom")}</h3>
              <button className="text-xs text-sky-400 hover:text-sky-300" onClick={() => setEditing(null)}>{t("highlight.add")}</button>
            </div>
            {custom.length === 0 ? <p className="text-xs text-neutral-500">{t("highlight.customEmpty")}</p>
              : <ul className="divide-y divide-neutral-800">{custom.map(row)}</ul>}
          </section>
          <section>
            <h3 className="mb-1 text-sm font-semibold text-neutral-300">{t("highlight.builtin")}</h3>
            <ul className="divide-y divide-neutral-800">{builtin.map(row)}</ul>
          </section>
        </div>
      )}
    </Modal>
  );
}

interface EditorProps {
  rule: Rule | null;
  onCancel: () => void;
  /** Devuelve el error a mostrar, o `null` si se guardó. */
  onSave: (id: string | null, input: RuleInput) => Promise<string | null>;
}

function RuleEditor({ rule, onCancel, onSave }: EditorProps) {
  const t = useT();
  const [form, setForm] = useState<RuleInput>(rule
    ? { name: rule.name, pattern: rule.pattern, color: rule.color, bold: rule.bold, ignoreCase: rule.ignoreCase, vendors: rule.vendors }
    : { name: "", pattern: "", color: "brightMagenta", bold: false, ignoreCase: false, vendors: [] });
  const [check, setCheck] = useState<{ ok: boolean; text: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const set = <K extends keyof RuleInput>(k: K, v: RuleInput[K]) => setForm((f) => ({ ...f, [k]: v }));

  // Validación en Rust mientras se escribe (el mismo motor que lo aplicará).
  useEffect(() => {
    if (!form.pattern) { setCheck(null); return; }
    const timer = window.setTimeout(() => {
      highlightCheckPattern(form.pattern, form.ignoreCase)
        .then(() => setCheck({ ok: true, text: t("highlight.patternOk") }))
        .catch((e) => setCheck({ ok: false, text: errorText(t, asCmdError(e)) }));
    }, 200);
    return () => window.clearTimeout(timer);
  }, [form.pattern, form.ignoreCase, t]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError(await onSave(rule?.id ?? null, form));
  };
  const toggleVendor = (v: string) =>
    set("vendors", form.vendors.includes(v) ? form.vendors.filter((x) => x !== v) : [...form.vendors, v]);

  return (
    <form onSubmit={submit} className="space-y-3">
      <h3 className="text-sm font-semibold">{rule ? t("highlight.editTitle") : t("highlight.addTitle")}</h3>
      <Label text={t("highlight.name")}>
        <input className={input} autoFocus value={form.name} onChange={(e) => set("name", e.target.value)} />
      </Label>
      <Label text={t("highlight.pattern")} hint={t("highlight.patternHint")}>
        <input className={`${input} font-mono`} value={form.pattern} spellCheck={false}
          onChange={(e) => set("pattern", e.target.value)} data-testid="hl-pattern" />
      </Label>
      {check && <p className={`text-xs ${check.ok ? "text-emerald-400" : "text-red-400"}`}>{check.text}</p>}
      <div className="flex flex-wrap items-center gap-4 text-sm">
        <label className="flex items-center gap-2">
          <span className="text-neutral-400">{t("highlight.color")}</span>
          <select className={`${input} w-40`} value={form.color} onChange={(e) => set("color", e.target.value as RuleInput["color"])}>
            {COLORS.map((c) => <option key={c} value={c}>{t(`highlight.colors.${c}`)}</option>)}
          </select>
        </label>
        <Swatch rule={form} />
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={form.bold} onChange={(e) => set("bold", e.target.checked)} /> {t("highlight.bold")}
        </label>
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={form.ignoreCase} onChange={(e) => set("ignoreCase", e.target.checked)} /> {t("highlight.ignoreCase")}
        </label>
      </div>
      <div className="text-sm">
        <span className="text-neutral-400">{t("highlight.vendors")}</span>
        <div className="mt-1 flex flex-wrap gap-1">
          <button type="button" onClick={() => set("vendors", [])}
            className={`rounded border px-2 py-0.5 text-xs ${form.vendors.length === 0 ? "border-sky-600 text-sky-300" : "border-neutral-700 text-neutral-400"}`}>
            {t("highlight.allVendors")}
          </button>
          {VENDOR_IDS.map((v) => (
            <button key={v} type="button" onClick={() => toggleVendor(v)}
              className={`rounded border px-2 py-0.5 text-xs ${form.vendors.includes(v) ? "border-sky-600 text-sky-300" : "border-neutral-700 text-neutral-400"}`}>
              {VENDOR_NAMES[v]}
            </button>
          ))}
        </div>
      </div>
      {error && <p className="text-sm text-red-400">{error}</p>}
      <div className="flex justify-end gap-2">
        <button type="button" className={btn} onClick={onCancel}>{t("common.cancel")}</button>
        <button type="submit" className={btnPrimary} disabled={check?.ok === false}>{t("common.save")}</button>
      </div>
    </form>
  );
}

