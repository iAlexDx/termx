// Construye latest.json (formato estático de tauri-plugin-updater) con los paquetes firmados
// descargados de los trabajos de compilación. Uso: node latest-json.mjs <dir> <owner/repo> <vX.Y.Z>
import { readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join } from "node:path";

const [dir, repo, tag] = process.argv.slice(2);
const files = [];
const walk = (d) => { for (const n of readdirSync(d)) { const p = join(d, n); statSync(p).isDirectory() ? walk(p) : files.push(p); } };
walk(dir);
// La edición Lite portable no se actualiza sola: sus archivos (TermX-Lite_*) no entran.
const updaterFiles = files.filter((f) => !/lite/i.test(basename(f)));

const url = (f) => `https://github.com/${repo}/releases/download/${tag}/${encodeURIComponent(basename(f))}`;
const platforms = {};
const add = (keys, re) => {
  const pkg = updaterFiles.find((f) => re.test(f));
  if (!pkg) throw new Error(`falta el paquete para ${keys.join(", ")}`);
  const signature = readFileSync(`${pkg}.sig`, "utf8").trim();
  for (const k of keys) platforms[k] = { signature, url: url(pkg) };
};
add(["linux-x86_64"], /\.AppImage$/);
add(["windows-x86_64"], /-setup\.exe$/);
// Binario universal: sirve a Apple Silicon y a Intel.
add(["darwin-aarch64", "darwin-x86_64"], /\.app\.tar\.gz$/);

console.log(JSON.stringify({
  version: tag.replace(/^v/, ""),
  notes: `TermX ${tag.replace(/^v/, "")}`,
  pub_date: new Date().toISOString(),
  platforms,
}, null, 2));
