// Licencia Pro de DESARROLLO para las E2E que usan funciones Pro (Multi-Exec, copiloto,
// scripts). La firma la llave de pruebas: solo vale en compilaciones de desarrollo.
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";

export function devLicense(root, args = []) {
  return execFileSync(`${root}/target/debug/termx-license`,
    ["issue", "--dev", "--licensee", "Laboratorio E2E", "--tier", "pro", "--seats", "5", ...args],
    { encoding: "utf8" }).trim();
}

export function installDevLicense(root, dataDir) {
  mkdirSync(dataDir, { recursive: true });
  writeFileSync(`${dataDir}/license.key`, `${devLicense(root)}\n`);
}
