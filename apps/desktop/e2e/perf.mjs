// Medidas de la Fase 1 sobre el binario release: 50 pestañas y un volcado grande. Ver e2e/README.md.
import { execSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";
import { mkdirSync } from "node:fs";

const ROOT = resolve(fileURLToPath(import.meta.url), "../../../..");
const SHOTS = process.env.SHOTS ?? "/tmp/termx-e2e/shots";
mkdirSync(SHOTS, { recursive: true });

const D = "http://127.0.0.1:4444";
const APP = process.env.APP ?? `${ROOT}/target/release/termx-desktop`;
const PORT = Number(process.env.PORT ?? 2223);
const TABS = Number(process.env.TABS ?? 50);
const FLOOD_MB = Number(process.env.FLOOD_MB ?? 200);
const EL = "element-6066-11e4-a52e-4f735466cecf";
let sid;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function wd(method, path, body) {
  const r = await fetch(`${D}${path}`, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const j = await r.json();
  if (j.value && j.value.error) throw new Error(`${method} ${path}: ${j.value.error} ${j.value.message}`);
  return j.value;
}
const s = (p) => `/session/${sid}${p}`;
const find = async (using, value) => (await wd("POST", s("/element"), { using, value }))[EL];
const exec = (script, args = []) => wd("POST", s("/execute/sync"), { script, args });
async function waitFind(fn, ms = 15000) {
  const t0 = Date.now(); let last;
  while (Date.now() - t0 < ms) { try { return await fn(); } catch (e) { last = e; await sleep(100); } }
  throw last;
}
const click = async (el) => exec(`arguments[0].click()`, [{ [EL]: el }]);
async function setInput(el, value) {
  await exec(`const el = arguments[0]; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, arguments[1]); el.dispatchEvent(new Event("input", { bubbles: true }));`, [{ [EL]: el }, value]);
}
async function shot(name) {
  writeFileSync(`${SHOTS}/${name}.png`, Buffer.from(await wd("GET", s("/screenshot")), "base64"));
}

/** PSS (MiB) de la app y de los procesos de WebKit. */
function memory() {
  const out = execSync(`for p in $(pgrep -f '^(${APP}|/usr/lib/.*webkit2gtk-4.1/WebKit)'); do n=$(tr '\\0' ' ' < /proc/$p/cmdline | cut -c1-60); pss=$(awk '/^Pss:/{print $2}' /proc/$p/smaps_rollup 2>/dev/null); echo "$pss $n"; done`).toString();
  let total = 0; const rows = [];
  for (const line of out.trim().split("\n")) {
    const [kb, ...name] = line.split(" ");
    if (!kb || name.join(" ").includes("pgrep") || name.join(" ").includes("tauri-driver")) continue;
    total += Number(kb); rows.push(`${(Number(kb) / 1024).toFixed(0)} MiB ${name.join(" ")}`);
  }
  return { total: total / 1024, rows };
}

async function quickConnect(i) {
  if (i > 0) await click(await find("css selector", 'button[aria-label="Nueva sesión"]'));
  const host = await waitFind(() => find("css selector", 'input[placeholder="host o IP"]'));
  await setInput(host, "127.0.0.1");
  await setInput(await find("css selector", 'input[type="number"]'), String(PORT));
  await setInput(await find("css selector", 'input[placeholder="usuario"]'), "admin");
  await setInput(await find("css selector", 'input[placeholder="contraseña"]'), "lab");
  await exec(`[...document.querySelectorAll("form button[type=submit]")].pop().click()`);
}

const screens = () => exec(`return [...document.querySelectorAll(".xterm")].length`);

sid = (await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } })).sessionId;
try {
  await waitFind(() => find("xpath", `//h1[contains(., "Conexión rápida")]`), 20000);
  await sleep(1500);
  const base = memory();
  console.log(`Arranque: ${base.total.toFixed(0)} MiB`);
  base.rows.forEach((r) => console.log("   ", r));

  // Primera conexión: aceptar la llave de host (el resto ya no pregunta).
  const tConnect = Date.now();
  await quickConnect(0);
  const trust = await waitFind(() => find("xpath", '//button[contains(., "Confiar y guardar")]'), 5000).catch(() => null);
  if (trust) await click(trust);
  await waitFind(async () => { if (!(await exec(`return [...(window.__termxScreens?.values() ?? [])].map(f => f()).join("")`)).includes("LAB-RT01>")) throw 0; return 1; });
  // Tiempo de apertura de una sesión ya conocida: clic en Conectar → prompt en pantalla.
  const tOne = Date.now();
  await quickConnect(1);
  await waitFind(async () => {
    const n = await exec(`return [...(window.__termxScreens?.values() ?? [])].filter(f => f().includes("LAB-RT01>")).length`);
    if (n < 2) throw new Error("aún no");
    return true;
  });
  console.log(`Sesión abierta (clic → prompt): ${Date.now() - tOne} ms`);
  for (let i = 2; i < TABS; i++) await quickConnect(i);
  await waitFind(async () => { if ((await screens()) < TABS) throw new Error("faltan pestañas"); return true; }, 60000);
  // Esperar a que todas muestren el prompt (título con fingerprint).
  await waitFind(async () => {
    const n = await exec(`return [...document.querySelectorAll("nav button[title]")].filter(b => b.textContent.includes("LAB-RT01")).length`);
    if (n < TABS) throw new Error(`solo ${n}`);
    return true;
  }, 60000);
  const openSecs = (Date.now() - tConnect) / 1000;
  await sleep(3000);
  const m50 = memory();
  console.log(`${TABS} pestañas abiertas en ${openSecs.toFixed(1)} s (incluye rellenar el formulario 50 veces)`);
  console.log(`Memoria con ${TABS} pestañas: ${m50.total.toFixed(0)} MiB`);
  m50.rows.forEach((r) => console.log("   ", r));
  await shot("perf-50-pestanas");

  // Volcado grande en la pestaña activa, midiendo los fotogramas de la UI mientras tanto.
  await exec(`window.__gaps = []; let last = performance.now(); window.__stop = false;
    const f = (t) => { window.__gaps.push(t - last); last = t; if (!window.__stop) requestAnimationFrame(f); };
    requestAnimationFrame(f);`);
  const ta = await find("xpath", `//main/div[not(contains(@class,"hidden"))]//div[contains(@class,"ring-1")]//textarea`);
  const t0 = Date.now();
  await wd("POST", s(`/element/${ta}/value`), { text: `flood ${FLOOD_MB * 1024}\r` });
  let peak = 0;
  const lastLine = () => exec(`const fs = [...(window.__termxScreens?.values() ?? [])]; const f = fs[fs.length - 1]; if (!f) return ""; const t = f().trimEnd(); return t.slice(-40)`);
  for (;;) {
    await sleep(500);
    peak = Math.max(peak, memory().total);
    if (Date.now() - t0 > 900000) throw new Error("volcado demasiado lento");
    const tail = await lastLine();
    if (Date.now() - t0 > 2000 && tail.endsWith("LAB-RT01>")) break;
  }
  const secs = (Date.now() - t0) / 1000;
  const gaps = await exec(`window.__stop = true; const g = window.__gaps.slice(1).sort((a,b)=>a-b); return { n: g.length, p50: g[Math.floor(g.length*0.5)], p95: g[Math.floor(g.length*0.95)], p99: g[Math.floor(g.length*0.99)], max: g[g.length-1] }`);
  console.log(`Volcado de ${FLOOD_MB} MiB: ${secs.toFixed(1)} s (${(FLOOD_MB / secs).toFixed(1)} MiB/s)`);
  console.log(`Memoria pico durante el volcado: ${peak.toFixed(0)} MiB`);
  console.log(`Fotogramas de la UI durante el volcado: ${JSON.stringify(gaps)}`);
  await shot("perf-volcado");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("perf-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}

