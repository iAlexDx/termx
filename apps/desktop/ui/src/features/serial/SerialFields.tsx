import { useEffect, useState } from "react";
import { Label, field, input } from "../../components/ui";
import type { SerialSettings } from "../../ipc/profiles";
import { BAUD_RATES, serialPorts, type PortInfo } from "../../ipc/serial";
import { useT } from "../../i18n";

interface Props {
  value: SerialSettings;
  onChange: (v: SerialSettings) => void;
  required?: boolean;
}

/** Puerto, velocidad, bits, paridad y control de flujo. El puerto se puede elegir de la
 *  lista del sistema o escribir a mano (adaptadores que el SO no enumera). */
export function SerialFields({ value, onChange, required }: Props) {
  const t = useT();
  const [ports, setPorts] = useState<PortInfo[] | null>(null);
  const refresh = () => { serialPorts().then(setPorts).catch(() => setPorts([])); };
  useEffect(refresh, []);
  const set = <K extends keyof SerialSettings>(k: K, v: SerialSettings[K]) => onChange({ ...value, [k]: v });
  const sel = `${field} w-full`;

  return (
    <div className="space-y-3">
      <Label text={t("serial.port")}
        hint={ports && ports.length === 0 ? t("serial.noPorts") : undefined}>
        <div className="flex gap-2">
          <input className={input} list="termx-serial-ports" required={required} value={value.port}
            placeholder={t("serial.portPlaceholder")} onChange={(e) => set("port", e.target.value)} />
          <datalist id="termx-serial-ports">
            {(ports ?? []).map((p) => <option key={p.name} value={p.name}>{p.description}</option>)}
          </datalist>
          <button type="button" className="shrink-0 rounded bg-neutral-800 px-2 text-xs hover:bg-neutral-700"
            onClick={refresh} title={t("serial.refresh")}>↻</button>
        </div>
      </Label>
      <div className="grid grid-cols-5 gap-2">
        <Label text={t("serial.baud")}>
          <select className={sel} value={value.baudRate} onChange={(e) => set("baudRate", Number(e.target.value))}>
            {BAUD_RATES.map((b) => <option key={b} value={b}>{b}</option>)}
          </select>
        </Label>
        <Label text={t("serial.dataBits")}>
          <select className={sel} value={value.dataBits} onChange={(e) => set("dataBits", Number(e.target.value))}>
            {[8, 7, 6, 5].map((b) => <option key={b} value={b}>{b}</option>)}
          </select>
        </Label>
        <Label text={t("serial.parity")}>
          <select className={sel} value={value.parity} onChange={(e) => set("parity", e.target.value as SerialSettings["parity"])}>
            <option value="none">{t("serial.parityNone")}</option>
            <option value="odd">{t("serial.parityOdd")}</option>
            <option value="even">{t("serial.parityEven")}</option>
          </select>
        </Label>
        <Label text={t("serial.stopBits")}>
          <select className={sel} value={value.stopBits} onChange={(e) => set("stopBits", Number(e.target.value))}>
            {[1, 2].map((b) => <option key={b} value={b}>{b}</option>)}
          </select>
        </Label>
        <Label text={t("serial.flow")}>
          <select className={sel} value={value.flowControl} onChange={(e) => set("flowControl", e.target.value as SerialSettings["flowControl"])}>
            <option value="none">{t("serial.flowNone")}</option>
            <option value="software">{t("serial.flowSoftware")}</option>
            <option value="hardware">{t("serial.flowHardware")}</option>
          </select>
        </Label>
      </div>
    </div>
  );
}
