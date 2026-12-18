import type { ProfileNode, Settings } from "../../ipc/profiles";

export const childrenOf = (nodes: ProfileNode[], parent: string | null) =>
  nodes.filter((n) => n.parent === parent);

/** Ancestros del padre hacia la raíz (el primero es el padre directo). */
export function ancestors(nodes: ProfileNode[], parent: string | null): ProfileNode[] {
  const out: ProfileNode[] = [];
  let cur = parent;
  const seen = new Set<string>();
  while (cur && !seen.has(cur)) {
    seen.add(cur);
    const n = nodes.find((x) => x.id === cur);
    if (!n) break;
    out.push(n);
    cur = n.parent;
  }
  return out;
}

/** Valor heredado de un campo y de qué carpeta viene (para los placeholders del editor). */
export function inherited<K extends keyof Settings>(
  nodes: ProfileNode[],
  parent: string | null,
  key: K,
): { value: Settings[K]; from: string } | null {
  for (const a of ancestors(nodes, parent)) {
    if (a.settings[key] !== undefined) return { value: a.settings[key], from: a.name };
  }
  return null;
}

export const VENDORS: { vendor: string; os: string; label: string }[] = [
  { vendor: "cisco", os: "cisco_ios", label: "Cisco IOS / IOS-XE / NX-OS" },
  { vendor: "huawei", os: "huawei_vrp", label: "Huawei VRP" },
  { vendor: "hp_comware", os: "comware", label: "HPE Comware (H3C)" },
  { vendor: "hp_aruba", os: "aruba_os", label: "HPE Aruba (AOS-CX)" },
  { vendor: "juniper", os: "junos", label: "Juniper Junos" },
  { vendor: "nokia", os: "sros_md_cli", label: "Nokia SR OS" },
  { vendor: "mikrotik", os: "router_os", label: "MikroTik RouterOS" },
  { vendor: "fortinet", os: "forti_os", label: "Fortinet FortiOS" },
  { vendor: "linux", os: "linux", label: "Linux" },
];
