// Criterio de la Fase 4: con la IA apagada, 0 MB y 0 % de CPU adicionales.
// Mide un binario release (APP) con N pestañas: memoria (PSS de la app + WebKit), hilos del
// proceso de la app y CPU en reposo y durante un volcado. Se ejecuta una vez con el binario
// con IA (apagada) y otra con el compilado sin IA (`--no-default-features`), y se comparan.
// Además comprueba que el motor LLM simulado no recibe ni una petición y que la UI no
// descarga el código de IA. Ver e2e/README.md.
import { execSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";

const ROOT = resolve(fileURLToPath(import.meta.url), "../../../..");
const D = "http://127.0.0.1:4444";
const APP = process.env.APP ?? `${ROOT}/target/release/termx-desktop`;
const LABEL = process.env.LABEL ?? "app";
const PORT = Number(process.env.PORT ?? 2260);
const TABS = Number(process.env.TABS ?? 10);
const IDLE_SECS = Number(process.env.IDLE_SECS ?? 30);
const FLOOD_MB = Number(process.env.FLOOD_MB ?? 50);
const LLM = process.env.LLM ?? "http://127.0.0.1:11434";
let sid;

async function wd(method, path, body) {
  const r = await fetch(`${D}${path}`, {
    method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined,
  });
  const j = await r.json();
  if (j.value && j.value.error) throw new Error(`${method} ${path}: ${j.value.error} ${j.value.message}`);
  return j.value;
}
const s = (p) => `/session/${sid}${p}`;
const EL = "element-6066-11e4-a52e-4f735466cecf";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const find = async (using, value) => (await wd("POST", s("/element"), { using, value }))[EL];
const exec = (script, args = []) => wd("POST", s("/execute/sync"), { script, args });
async function waitFind(fn, ms = 15000) {
  const t0 = Date.now(); let last;
  while (Date.now() - t0 < ms) { try { return await fn(); } catch (e) { last = e; await sleep(150); } }
  throw last;
}
async function setInput(el, value) {
  await exec(`const el = arguments[0]; Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, arguments[1]);
    el.dispatchEvent(new Event("input", { bubbles: true }));`, [{ [EL]: el }, value]);
}

function pids() {
  const out = execSync(`pgrep -f '^(${APP}|/usr/lib/.*webkit2gtk-4.1/WebKit)' || true`).toString().trim();
  return out ? out.split("\n").map(Number).filter((p) => p !== process.pid) : [];
}
const appPid = () => Number(execSync(`pgrep -f '^${APP}' | head -1`).toString().trim());
/** PSS total en MiB. */
function pss() {
  let kb = 0;
  for (const p of pids()) {
    try { kb += Number(execSync(`awk '/^Pss:/{print $2}' /proc/${p}/smaps_rollup`).toString().trim() || 0); } catch { /* terminó */ }
  }
  return kb / 1024;
}
/** Segundos de CPU (usuario + sistema) consumidos hasta ahora por la app y WebKit. */
function cpuSecs() {
  const hz = Number(execSync("getconf CLK_TCK").toString().trim());
  let ticks = 0;
  for (const p of pids()) {
    try {
      const stat = execSync(`cat /proc/${p}/stat`).toString();
      const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
      ticks += Number(f[11]) + Number(f[12]); // utime, stime
    } catch { /* terminó */ }
  }
  return ticks / hz;
}
const threads = () => Number(execSync(`awk '/^Threads:/{print $2}' /proc/${appPid()}/status`).toString().trim());
const llmRequests = async () => (await (await fetch(`${LLM}/__stats`)).json()).requests;

async function quickConnect(i) {
  if (i > 0) await exec(`document.querySelector('button[aria-label="Nueva sesión"]').click()`);
  await setInput(await waitFind(() => find("css selector", 'input[placeholder="host o IP"]')), "127.0.0.1");
  await setInput(await find("css selector", 'input[aria-label="Puerto"]'), String(PORT));
  await setInput(await find("css selector", 'input[placeholder="usuario"]'), "admin");
  await setInput(await find("css selector", 'input[type="password"]'), "lab");
  await exec(`[...document.querySelectorAll("form button[type=submit]")].pop().click()`);
}
const promptsOnScreen = () =>
  exec(`return [...(window.__termxScreens?.values() ?? [])].filter(f => f().includes("LAB-RT01>")).length`);

const llmBefore = await llmRequests();
sid = (await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } })).sessionId;
try {
  await waitFind(() => find("css selector", "#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => find("xpath", `//h1[contains(., "Conexión rápida")]`), 20000);
  await sleep(2000);
  const startup = pss();

  await quickConnect(0);
  const trust = await waitFind(() => find("xpath", '//button[contains(., "Confiar y guardar")]'), 5000).catch(() => null);
  if (trust) await exec("arguments[0].click()", [{ [EL]: trust }]);
  await waitFind(async () => { if ((await promptsOnScreen()) < 1) throw new Error("sin prompt"); });
  for (let i = 1; i < TABS; i++) await quickConnect(i);
  await waitFind(async () => { const n = await promptsOnScreen(); if (n < TABS) throw new Error(`solo ${n}`); }, 60000);
  await sleep(5000);

  const memTabs = pss();
  const thr = threads();
  const c0 = cpuSecs();
  await sleep(IDLE_SECS * 1000);
  const idleCpu = ((cpuSecs() - c0) / IDLE_SECS) * 100;
  const memIdle = pss();

  // Actividad: un volcado en la pestaña activa (el camino caliente pasa por el fingerprinting).
  const ta = await find("xpath", `//main/div[not(contains(@class,"hidden"))]//div[contains(@class,"ring-1")]//textarea`);
  const c1 = cpuSecs();
  const t1 = Date.now();
  await wd("POST", s(`/element/${ta}/value`), { text: `flood ${FLOOD_MB * 1024}\r` });
  await waitFind(async () => {
    const tail = await exec(`const fs = [...(window.__termxScreens?.values() ?? [])]; return (fs[fs.length - 1]?.() ?? "").trimEnd().slice(-20)`);
    if (Date.now() - t1 < 2000 || !tail.endsWith("LAB-RT01>")) throw new Error("volcando");
  }, 600000);
  const floodSecs = (Date.now() - t1) / 1000;
  const floodCpu = cpuSecs() - c1;

  const aiStatus = await exec(`return window.__TAURI_INTERNALS__.invoke("ai_status")`).catch(() => null);
  const aiChunks = await exec(`return performance.getEntriesByType("resource").map(e => e.name)
    .filter(n => ["features/ai/", "AiSettingsPanel", "CopilotPanel"].some(k => n.includes(k))).length`);
  const llmCalls = (await llmRequests()) - llmBefore;

  const result = {
    label: LABEL, tabs: TABS,
    startupMiB: +startup.toFixed(1), tabsMiB: +memTabs.toFixed(1), idleMiB: +memIdle.toFixed(1),
    appThreads: thr, idleCpuPct: +idleCpu.toFixed(2),
    floodMB: FLOOD_MB, floodSecs: +floodSecs.toFixed(1), floodCpuSecs: +floodCpu.toFixed(2),
    aiAvailable: aiStatus?.available ?? null, aiEnabled: aiStatus?.enabled ?? null,
    aiChunksLoaded: aiChunks, llmRequests: llmCalls,
  };
  console.log(JSON.stringify(result));
  if (aiChunks !== 0 || llmCalls !== 0 || aiStatus?.enabled) process.exitCode = 1;
} catch (e) {
  console.error("FALLO:", e.message);
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
