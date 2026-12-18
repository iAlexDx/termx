// E2E de los temas de color contra la app real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";
import { mkdirSync } from "node:fs";

const ROOT = resolve(fileURLToPath(import.meta.url), "../../../..");
const SHOTS = process.env.SHOTS ?? "/tmp/termx-e2e/shots";
mkdirSync(SHOTS, { recursive: true });

const D = "http://127.0.0.1:4444";
const APP = process.env.APP ?? `${ROOT}/target/debug/termx-desktop`;
const DATA = process.env.TERMX_DATA_DIR ?? "/tmp/termx-e2e-data";
const FAKE = `${ROOT}/target/debug/termx-fake-device`;
let sid;

async function wd(method, path, body) {
  const r = await fetch(`${D}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const j = await r.json();
  if (j.value && j.value.error) throw new Error(`${method} ${path}: ${j.value.error} ${j.value.message}`);
  return j.value;
}
const s = (p) => `/session/${sid}${p}`;
const EL = "element-6066-11e4-a52e-4f735466cecf";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function find(using, value) {
  const v = await wd("POST", s("/element"), { using, value });
  return v[EL];
}
const css = (q) => find("css selector", q);
const xp = (q) => find("xpath", q);
async function waitFind(fn, ms = 10000) {
  const t0 = Date.now();
  let last;
  while (Date.now() - t0 < ms) {
    try { return await fn(); } catch (e) { last = e; await sleep(150); }
  }
  throw last;
}
const click = (el) => wd("POST", s(`/element/${el}/click`), {});
const type = (el, text) => wd("POST", s(`/element/${el}/value`), { text });
const exec = (script, args = []) => wd("POST", s("/execute/sync"), { script, args });
async function shot(name) {
  const b64 = await wd("GET", s("/screenshot"));
  writeFileSync(`${SHOTS}/${name}.png`, Buffer.from(b64, "base64"));
  console.log("captura", name);
}
const button = (text) => waitFind(() => xp(`//button[contains(normalize-space(.), "${text}")]`));
async function setInput(el, value) {
  // React: usar el setter nativo y disparar input.
  await exec(`const el = arguments[0]; const proto = el.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : el.tagName === "SELECT" ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, "value").set.call(el, arguments[1]);
    el.dispatchEvent(new Event(el.tagName === "SELECT" ? "change" : "input", { bubbles: true }));`, [{ [EL]: el }, value]);
}
const labeled = (label, tag = "input") =>
  waitFind(() => xp(`//label[span[normalize-space(.)="${label}"]]//${tag}`));
async function screenText() {
  return exec(`return [...(window.__termxScreens?.values() ?? [])].map(f => f()).join("\\n---\\n")`);
}
async function waitScreen(needle, ms = 10000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {
    const t = await screenText();
    if (t.includes(needle)) return t;
    await sleep(200);
  }
  throw new Error(`no apareció ${needle} en pantalla:\n${await screenText()}`);
}
async function typeTerminal(text) {
  const ta = await css("main > div.flex .ring-1 .xterm-helper-textarea, main > div.flex .ring-2 .xterm-helper-textarea");
  await type(ta, text);
}
/** Color de la primera celda de `needle` en el panel `i` (orden de montaje). */
async function colorOf(needle, i = 0) {
  return exec(`return [...(window.__termxColors?.values() ?? [])][arguments[1]]?.(arguments[0]) ?? null`, [needle, i]);
}
async function screenOf(i) {
  return exec(`return [...(window.__termxScreens?.values() ?? [])][arguments[0]]?.() ?? ""`, [i]);
}
async function waitPane(i, needle, ms = 10000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {
    const t = await screenOf(i);
    if (t.includes(needle)) return t;
    await sleep(200);
  }
  throw new Error(`no apareció ${needle} en el panel ${i}:\n${await screenOf(i)}`);
}
function expect(cond, msg) {
  if (!cond) throw new Error(msg);
}
const badge = (vendor, mode) =>
  waitFind(() => css(`nav [data-testid="vendor-badge"][data-vendor="${vendor}"]${mode ? `[data-mode="${mode}"]` : ""}`), 10000);

async function quick(port, user = "admin") {
  await click(await css('nav button[aria-label="Nueva sesión"]'));
  await setInput(await waitFind(() => css('input[placeholder="host o IP"]')), "127.0.0.1");
  await setInput(await css('input[aria-label="Puerto"]'), String(port));
  await setInput(await css('input[placeholder="usuario"]'), user);
  await setInput(await css('input[type="password"]'), "lab");
  await click(await button("Conectar"));
  await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
  await click(await button("Confiar y guardar"));
}

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
const THEMES = { violet: "rgb(13, 16, 23)", ocean: "rgb(11, 21, 32)", forest: "rgb(13, 17, 15)", ember: "rgb(18, 15, 13)", light: "rgb(251, 252, 253)" };
const bodyBg = () => exec(`return getComputedStyle(document.body).backgroundColor`);
async function pickTheme(id) {
  await click(await css('[data-testid="theme-toggle"]'));
  await click(await waitFind(() => css(`[data-testid="theme-menu"] [data-theme-id="${id}"]`)));
  await sleep(400);
  expect(await exec(`return document.documentElement.dataset.theme`) === id, `tema ${id} no aplicado`);
  const bg = await bodyBg();
  expect(bg === THEMES[id], `fondo de ${id}: esperaba ${THEMES[id]}, llegó ${bg}`);
}
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 820 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); localStorage.removeItem("termx.theme"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);
  expect(await bodyBg() === THEMES.violet, "el tema por defecto debe ser violeta");

  // Sesión Cisco con salida resaltada para ver la paleta ANSI de cada tema.
  await quick(2240);
  await waitPane(0, "LAB-RT01>", 15000);
  await typeTerminal("enable\r");
  await typeTerminal("show ip interface brief\r");
  await waitPane(0, "Loopback0");
  await typeTerminal("show logging\r");
  await waitPane(0, "ADJCHANGE");
  await typeTerminal("foo\r");
  await waitPane(0, "% Invalid input");

  let n = 1;
  for (const id of Object.keys(THEMES)) {
    await pickTheme(id);
    await shot(`${String(n++).padStart(2, "0")}-tema-${id}`);
  }
  // Menú abierto (tema claro) y formulario de conexión rápida en claro.
  await click(await css('[data-testid="theme-toggle"]'));
  await waitFind(() => css('[data-testid="theme-menu"]'));
  await sleep(200);
  await shot(`${String(n++).padStart(2, "0")}-menu-temas`);
  await exec(`document.querySelector('[data-testid="theme-menu"]').parentElement.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }))`);
  await click(await css('nav button[aria-label="Nueva sesión"]'));
  await sleep(300);
  await shot(`${String(n++).padStart(2, "0")}-claro-conexion`);

  // El tema elegido sobrevive a un reinicio de la UI.
  await exec(`location.reload()`);
  await sleep(800);
  await waitFind(() => css("#root nav"), 20000);
  expect(await bodyBg() === THEMES.light, "el tema claro no se recordó tras recargar");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
