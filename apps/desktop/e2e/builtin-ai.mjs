// E2E del motor de IA integrado contra la app real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
// TermX arranca su propio llama-server: aquí `termx-fake-llm` hace ese papel
// (TERMX_LLAMA_SERVER) y la descarga del modelo sale de un servidor local lento
// (TERMX_AI_DOWNLOAD_BASE), así se ve el progreso y la cancelación.
import { writeFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { installDevLicense } from "./license.mjs";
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
async function click(el) {
  try {
    await wd("POST", s(`/element/${el}/click`), {});
  } catch (e) {
    // WebKitWebDriver a veces da "intercepted" mientras el diseño se recoloca: clic por JS.
    if (!String(e.message).includes("intercepted")) throw e;
    await exec("arguments[0].click()", [{ [EL]: el }]);
  }
}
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



// Servidor de descarga lento: ~25 MB/s de ceros, para ver la barra de progreso.
const DL_PORT = Number(process.env.DL_PORT ?? 8899);
const dl = createServer((req, res) => {
  res.writeHead(200, { "content-type": "application/octet-stream" });
  const chunk = Buffer.alloc(256 * 1024);
  const timer = setInterval(() => { if (!res.write(chunk)) {} }, 10);
  req.on("close", () => clearInterval(timer));
}).listen(DL_PORT, "127.0.0.1");

const aiState = () => exec(`return document.querySelector('[data-testid="ai-state"]')?.innerText ?? ""`);
const lastLine = (t) => t.split("\n").map((l) => l.trimEnd()).filter(Boolean).pop() ?? "";
const entryText = (i = 0) =>
  exec(`return document.querySelectorAll('[data-testid="copilot-entry"]')[arguments[0]]?.innerText ?? ""`, [i]);

rmSync(DATA, { recursive: true, force: true });
installDevLicense(ROOT, DATA);
const MODELS_SRC = "/tmp/termx-e2e-models";
mkdirSync(MODELS_SRC, { recursive: true });
const demo = `${MODELS_SRC}/TermX-demo-Q4_K_M.gguf`;
writeFileSync(demo, Buffer.concat([Buffer.from("GGUF"), Buffer.alloc(4096)]));

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 860 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);

  await quick(2250);
  await waitPane(0, "<LAB-HW01>", 15000);
  await typeTerminal("show ip interface brief\r");
  await waitPane(0, "Error: Unrecognized command");

  // 1) Ajustes → IA: por defecto el motor integrado, sin modelo todavía.
  await click(await css('[data-testid="ai-toggle"]'));
  await waitFind(() => css('[data-testid="ai-builtin"] [data-testid="ai-catalog"] li'));
  const provider = await exec(`return document.querySelector('[data-testid="ai-provider"]').value`);
  expect(provider === "builtin", `proveedor por defecto: ${provider}`);
  const enableText = await exec(`return document.querySelector('[data-testid="ai-enable"]').innerText`);
  expect(enableText.includes("Descargar modelo"), `el botón principal debía ofrecer descargar: ${enableText}`);
  await sleep(300);
  await shot("01-motor-integrado-sin-modelo");

  // 2) Descargar el modelo ligero: progreso en vivo y cancelación.
  await click(await waitFind(() => css('[data-testid="ai-model-qwen3-1.7b-q4"] [data-testid="ai-download"]')));
  await waitFind(() => css('[data-testid="ai-download-progress"]'), 8000);
  await sleep(2500);
  const progress = await exec(`return document.querySelector('[data-testid="ai-download-progress"]').innerText`);
  expect(/Descargando .* de .*\(\d+ %\)/.test(progress), `progreso: ${progress}`);
  console.log("progreso:", progress);
  await shot("02-descargando");
  await click(await css('[data-testid="ai-download-cancel"]'));
  await waitFind(async () => {
    if (await exec(`return !!document.querySelector('[data-testid="ai-download-progress"]')`)) throw new Error("sigue descargando");
  }, 8000);

  // 3) Importar un .gguf (equipos sin Internet) y encender: TermX arranca el motor.
  await exec(`window.__termxNextPath = arguments[0]`, [demo]);
  await click(await css('[data-testid="ai-import"]'));
  const radio = await waitFind(() => xp(`//li[contains(., "TermX-demo-Q4_K_M.gguf")]//input[@type="radio"]`), 8000);
  await click(radio);
  await click(await css('[data-testid="ai-enable"]'));
  await waitFind(async () => {
    const t = await aiState();
    if (!t.includes("TermX-demo-Q4_K_M")) throw new Error(t);
  }, 20000);
  console.log("estado:", await aiState());
  await sleep(300);
  await shot("03-encendida-motor-integrado");
  await click(await css('div[role="dialog"] button[aria-label="Cerrar"]'));

  // 4) El copiloto responde a través del motor integrado.
  await click(await css('[data-testid="ai-toggle"]'));
  await waitFind(() => css('[data-testid="copilot-panel"]'));
  await sleep(400);
  await click(await css('[data-testid="copilot-explain"]'));
  await waitFind(async () => {
    const t = await entryText(0);
    if (!t.includes("display interface brief")) throw new Error(t);
  }, 15000);
  await shot("04-copiloto-motor-integrado");

  // 5) En inglés.
  await exec(`localStorage.setItem("termx.lang", "en"); location.reload();`);
  await sleep(800);
  await waitFind(() => css("#root nav"), 20000);
  // La IA vuelve encendida al arrancar; los ajustes se abren desde el copiloto.
  await waitFind(async () => { if (!(await aiState().catch(() => "")) && !(await exec(`return !!document.querySelector('[data-testid="ai-toggle"]')`))) throw new Error("sin barra"); }, 10000);
  await click(await waitFind(() => css('[data-testid="ai-toggle"]')));
  await click(await waitFind(() => css('[data-testid="copilot-panel"] button[title="Local AI"]'), 15000));
  await waitFind(() => css('[data-testid="ai-builtin"] [data-testid="ai-catalog"] li'), 8000);
  await sleep(300);
  await shot("05-ingles");
  console.log("OK motor integrado");
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
  dl.close();
}
