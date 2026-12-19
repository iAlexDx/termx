// Descarga el motor de IA integrado (llama-server de llama.cpp, licencia MIT) de una versión
// fijada y lo deja listo para que `tauri build` lo meta en el instalador.
//
//   node scripts/fetch-engine.mjs [--target <triple>] [--config-out <archivo.json>]
//
// * Windows / Linux: `src-tauri/engine/<os>-<arch>/` (llama-server + bibliotecas), como recurso.
// * macOS: `src-tauri/binaries/llama-server-<triple>` (externalBin) y las .dylib como
//   frameworks, para que Tauri las firme y notarice con la app. En `universal-apple-darwin`
//   se unen arm64 y x64 con lipo (si llama.cpp ya no publica x64, solo arm64 y se avisa).
// * `--config-out` escribe el fragmento de tauri.conf.json que añade todo eso al paquete.
//
// La versión se cambia aquí (o con TERMX_LLAMA_CPP_TAG) y se prueba en CI con un modelo real.
import { execFileSync } from "node:child_process";
import {
  chmodSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const TAG = process.env.TERMX_LLAMA_CPP_TAG || "b13468";
const REPO = "ggml-org/llama.cpp";

const tauriDir = join(dirname(fileURLToPath(import.meta.url)), "..", "src-tauri");
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
};
const sh = (cmd, args, opts = {}) => execFileSync(cmd, args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], ...opts });
const hostTriple = () => /host: (\S+)/.exec(sh("rustc", ["-vV"]))[1];

// Paquete de llama.cpp para cada destino. Windows y Linux: compilación CPU (funciona en
// cualquier equipo); macOS: Metal (GPU de Apple) incluido.
const TARGETS = {
  "x86_64-unknown-linux-gnu": { plat: "linux-x86_64", asset: /-bin-ubuntu-x64\.(tar\.gz|zip)$/ },
  "x86_64-pc-windows-msvc": { plat: "windows-x86_64", asset: /-bin-win-cpu-x64\.zip$/ },
  "aarch64-pc-windows-msvc": { plat: "windows-aarch64", asset: /-bin-win-cpu-arm64\.zip$/ },
  "aarch64-apple-darwin": { plat: "macos-aarch64", asset: /-bin-macos-arm64\.(tar\.gz|zip)$/ },
  "x86_64-apple-darwin": { plat: "macos-x86_64", asset: /-bin-macos-x64\.(tar\.gz|zip)$/ },
};

const triple = arg("--target") || hostTriple();
const configOut = arg("--config-out");

async function api(path) {
  const headers = { "User-Agent": "termx-build", Accept: "application/vnd.github+json" };
  if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  const r = await fetch(`https://api.github.com/${path}`, { headers });
  if (!r.ok) throw new Error(`GitHub API ${path}: ${r.status} ${await r.text()}`);
  return r.json();
}

async function download(url, dest) {
  const r = await fetch(url, { headers: { "User-Agent": "termx-build" }, redirect: "follow" });
  if (!r.ok) throw new Error(`descarga ${url}: ${r.status}`);
  writeFileSync(dest, Buffer.from(await r.arrayBuffer()));
}

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else out.push(p);
  }
  return out;
}

// Las bibliotecas propias de otras herramientas de llama.cpp (llama-cli-impl, llama-bench-impl…)
// no hacen falta: solo llama-server.
const isLib = (name) =>
  (/\.(dll|dylib)$/i.test(name) || /\.so(\.\d+)*$/.test(name)) && !/^(lib)?llama-(?!server-).*-impl\./.test(name);

/**
 * Qué copiar de las bibliotecas: en Linux vienen como cadena de enlaces
 * (`libx.so` → `libx.so.0` → `libx.so.0.0.N`). Se copia el contenido una sola vez, con el
 * nombre SONAME (`libx.so.0`) que es el que buscan los ejecutables; el resto, tal cual.
 */
function libCopies(libs) {
  // Agrupa por archivo real (el destino puede estar fuera de la carpeta de llama-server).
  const groups = new Map();
  for (const f of libs) {
    const real = realpathSync(f);
    if (!groups.has(real)) groups.set(real, new Set([basename(real)]));
    groups.get(real).add(basename(f));
  }
  const out = [];
  for (const [real, names] of groups) {
    const all = [...names];
    // libx.so.0 (Linux) o libx.0.dylib (macOS): una sola cifra de versión.
    const soname = all.filter((n) => /^[^.]+\.so\.\d+$/.test(n) || /^[^.]+\.\d+\.dylib$/.test(n));
    const local = all.filter((n) => libs.some((f) => basename(f) === n));
    for (const n of soname.length ? soname : local) out.push([real, n]);
  }
  console.log(`  bibliotecas: ${out.map(([, n]) => n).join(", ")}`);
  return out;
}

/** Descarga y extrae el paquete de un destino; devuelve { server, libs } (rutas temporales). */
async function fetchTarget(release, t) {
  const asset = release.assets.find((a) => t.asset.test(a.name));
  if (!asset) return null;
  const work = mkdtempSync(join(tmpdir(), "termx-engine-"));
  const archive = join(work, asset.name);
  console.log(`↓ ${asset.name} (${(asset.size / 1048576).toFixed(1)} MiB)`);
  await download(asset.browser_download_url, archive);
  const out = join(work, "x");
  mkdirSync(out);
  if (asset.name.endsWith(".zip") && process.platform === "linux") sh("unzip", ["-q", archive, "-d", out]);
  else sh("tar", ["-xf", archive, "-C", out]);
  const files = walk(out);
  const server = files.find((f) => /^llama-server(\.exe)?$/.test(basename(f)));
  if (!server) throw new Error(`${asset.name} no contiene llama-server`);
  // Bibliotecas junto a llama-server (ggml, llama, backends de CPU…).
  const libs = files.filter((f) => dirname(f) === dirname(server) && isLib(basename(f)));
  return { server, libs, asset: asset.name };
}

const release = await api(`repos/${REPO}/releases/tags/${TAG}`);
const licenseText = await (await fetch(`https://raw.githubusercontent.com/${REPO}/${TAG}/LICENSE`)).text();
const notice = (assets) => `llama.cpp ${TAG} (https://github.com/${REPO}) · licencia MIT\nPaquetes: ${assets.join(", ")}\n`;

const config = { bundle: { resources: {} } };
const isMac = triple.endsWith("-apple-darwin");
const plat = triple === "universal-apple-darwin" ? "macos-universal" : TARGETS[triple]?.plat;
if (!plat) throw new Error(`destino no soportado: ${triple}`);

// Licencia y versión siempre van como recurso, en engine/<os>-<arch>/.
const engineDir = join(tauriDir, "engine", plat);
rmSync(join(tauriDir, "engine"), { recursive: true, force: true });
mkdirSync(engineDir, { recursive: true });
writeFileSync(join(engineDir, "LICENSE-llama.cpp.txt"), licenseText);

if (!isMac) {
  const got = await fetchTarget(release, TARGETS[triple]);
  if (!got) throw new Error(`llama.cpp ${TAG} no publica paquete para ${triple}`);
  copyFileSync(got.server, join(engineDir, basename(got.server)));
  for (const [src, name] of libCopies(got.libs)) copyFileSync(src, join(engineDir, name));
  if (process.platform !== "win32") chmodSync(join(engineDir, basename(got.server)), 0o755);
  writeFileSync(join(engineDir, "VERSION.txt"), notice([got.asset]));
  config.bundle.resources[`engine/${plat}/`] = `engine/${plat}/`;
} else {
  const parts = triple === "universal-apple-darwin" ? ["aarch64-apple-darwin", "x86_64-apple-darwin"] : [triple];
  const got = [];
  for (const p of parts) {
    const r = await fetchTarget(release, TARGETS[p]);
    if (r) got.push(r);
    else console.warn(`::warning::llama.cpp ${TAG} no publica paquete para ${p}: ese procesador no tendrá motor integrado`);
  }
  if (!got.length) throw new Error(`llama.cpp ${TAG} no publica paquete para ${triple}`);
  const binDir = join(tauriDir, "binaries");
  const fwDir = join(tauriDir, "engine-macos");
  rmSync(fwDir, { recursive: true, force: true });
  mkdirSync(binDir, { recursive: true });
  mkdirSync(fwDir, { recursive: true });
  const merge = (inputs, dest) => {
    if (inputs.length === 1) copyFileSync(inputs[0], dest);
    else sh("lipo", ["-create", ...inputs, "-output", dest]);
  };
  const server = join(binDir, `llama-server-${triple}`);
  merge(got.map((g) => g.server), server);
  chmodSync(server, 0o755);
  // Las .dylib van a Contents/Frameworks: el ejecutable (Contents/MacOS) debe buscarlas allí.
  sh("install_name_tool", ["-add_rpath", "@executable_path/../Frameworks", server]);
  const frameworks = [];
  const copies = got.map((g) => libCopies(g.libs));
  for (const [, name] of copies[0]) {
    const all = copies.map((c) => c.find(([, n]) => n === name)?.[0]).filter(Boolean);
    const dest = join(fwDir, name);
    merge(all, dest);
    frameworks.push(relative(tauriDir, dest).replaceAll("\\", "/"));
  }
  console.log(sh("otool", ["-L", server]));
  writeFileSync(join(engineDir, "VERSION.txt"), notice(got.map((g) => g.asset)));
  config.bundle.externalBin = ["binaries/llama-server"];
  if (frameworks.length) config.bundle.macOS = { frameworks };
  config.bundle.resources[`engine/${plat}/`] = `engine/${plat}/`;
}

console.log(`✓ motor llama.cpp ${TAG} para ${triple}`);
if (configOut) {
  writeFileSync(configOut, JSON.stringify(config, null, 2));
  console.log(`✓ ${configOut}:\n${JSON.stringify(config, null, 2)}`);
}
