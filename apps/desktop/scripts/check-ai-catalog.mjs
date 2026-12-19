// Comprueba que cada modelo del catálogo de la IA integrada existe en Hugging Face con el
// tamaño y la suma SHA-256 fijados en crates/termx-ai/src/engine/catalog.rs.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const src = readFileSync(join(root, "crates/termx-ai/src/engine/catalog.rs"), "utf8");
const entries = [...src.matchAll(/\n    CatalogModel \{([\s\S]*?)\n    \}/g)].map(([, body]) => {
  const field = (k) => new RegExp(`${k}: "?([^",\\n]+)"?,`).exec(body)?.[1];
  return { id: field("id"), url: field("url"), sha256: field("sha256"), size: Number(field("size")?.replaceAll("_", "")) };
});
if (!entries.length) throw new Error("no se encontró ningún modelo en catalog.rs");

let failed = false;
for (const m of entries) {
  const [, repo, file] = /huggingface\.co\/([^/]+\/[^/]+)\/resolve\/main\/(.+)$/.exec(m.url);
  const r = await fetch(`https://huggingface.co/api/models/${repo}/tree/main`);
  const tree = await r.json();
  const entry = tree.find((e) => e.path === file);
  const sha = entry?.lfs?.oid;
  const size = entry?.lfs?.size ?? entry?.size;
  if (sha === m.sha256 && size === m.size) console.log(`✓ ${m.id}: ${file} · ${size} bytes · ${sha}`);
  else { console.log(`✗ ${m.id}: esperado ${m.size}/${m.sha256}, Hugging Face dice ${size}/${sha}`); failed = true; }
}
if (failed) process.exit(1);
