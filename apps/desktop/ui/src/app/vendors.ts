// Nombres de los fabricantes que detecta termx-fingerprint (`Vendor::as_str`).
export const VENDOR_NAMES: Record<string, string> = {
  linux: "Linux", cisco: "Cisco", huawei: "Huawei", hp_comware: "HPE Comware", hp_aruba: "HPE Aruba",
  juniper: "Juniper", nokia: "Nokia", mikrotik: "MikroTik", fortinet: "Fortinet",
};

/** Distintivo corto y color de cada fabricante en la pestaña. */
export const VENDOR_BADGES: Record<string, { short: string; color: string }> = {
  linux: { short: "LNX", color: "#d4a017" },
  cisco: { short: "CSCO", color: "#1ba0d7" },
  huawei: { short: "HW", color: "#e2231a" },
  hp_comware: { short: "CMW", color: "#01a982" },
  hp_aruba: { short: "ARUBA", color: "#ff8300" },
  juniper: { short: "JNPR", color: "#84b135" },
  nokia: { short: "NOKIA", color: "#4c7cf3" },
  mikrotik: { short: "MT", color: "#a33a3a" },
  fortinet: { short: "FGT", color: "#ee3124" },
};

export const VENDOR_IDS = Object.keys(VENDOR_NAMES);
