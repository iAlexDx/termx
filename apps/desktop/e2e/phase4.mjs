// E2E de la Fase 4 (IA local opcional) contra la app real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
import { writeFileSync } from "node:fs";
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


const LLM = process.env.LLM ?? "http://127.0.0.1:11434";
const llmStats = async () => (await fetch(`${LLM}/__stats`)).json();
const aiChunksLoaded = () =>
  exec(`return performance.getEntriesByType("resource").map(e => e.name)
    .filter(n => ["features/ai/", "AiSettingsPanel", "CopilotPanel"].some(k => n.includes(k)))`);
const lastLine = (t) => t.split("\n").map((l) => l.trimEnd()).filter(Boolean).pop() ?? "";
const entryText = (i = 0) =>
  exec(`return document.querySelectorAll('[data-testid="copilot-entry"]')[arguments[0]]?.innerText ?? ""`, [i]);
async function waitEntry(needle, ms = 15000) {
  return waitFind(async () => {
    const t = await entryText(0);
    if (!t.includes(needle)) throw new Error(`copiloto sin "${needle}": ${t}`);
    return t;
  }, ms);
}
/** Botón Insertar del comando `text` en la respuesta más reciente. */
const insertButton = (text) => waitFind(() =>
  xp(`(//div[@data-testid="copilot-entry"])[1]//li[code[normalize-space(.)="${text}"]]//button[@data-testid="copilot-insert"]`));

// Multi-Exec y el copiloto son Pro desde la Fase 5.
installDevLicense(ROOT, DATA);

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 820 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);

  // 1) IA apagada (por defecto): la app trabaja y no hay ni una petición ni código de IA.
  await quick(2250);
  await waitPane(0, "<LAB-HW01>", 15000);
  await badge("huawei", "user");
  await typeTerminal("show ip interface brief\r");
  await waitPane(0, "Error: Unrecognized command");
  await sleep(500);
  let st = await llmStats();
  expect(st.requests === 0, `con IA apagada el LLM recibió ${st.requests} peticiones`);
  let chunks = await aiChunksLoaded();
  expect(chunks.length === 0, `con IA apagada se cargó código de IA: ${chunks}`);
  console.log("IA apagada: 0 peticiones al motor y 0 módulos de IA cargados");

  // 2) Ajustes → IA: detectar el motor local y encender.
  await click(await css('[data-testid="ai-toggle"]'));
  await waitFind(() => css('[data-testid="ai-settings"]'));
  await sleep(300);
  await shot("01-ajustes-apagada");
  // Por defecto se propone el motor integrado; aquí se prueba un motor externo (Ollama).
  await setInput(await css('[data-testid="ai-provider"]'), "ollama");
  await click(await waitFind(() => css('[data-testid="ai-detect"]')));
  await waitFind(() => xp(`//ul[@data-testid="ai-detected"]//button[contains(., "Ollama")]`), 8000);
  st = await llmStats();
  expect(st.chats === 0, "detectar no debe preguntar nada al modelo");
  await click(await css('[data-testid="ai-enable"]'));
  await waitFind(async () => {
    const t = await exec(`return document.querySelector('[data-testid="ai-state"]')?.innerText ?? ""`);
    if (!t.includes("qwen2.5-coder:7b")) throw new Error(t);
  }, 8000);
  await sleep(200);
  await shot("02-ajustes-encendida");
  await click(await css('div[role="dialog"] button[aria-label="Cerrar"]'));

  // 3) Copiloto: explicar el último error (show en Huawei) e insertar la corrección.
  await click(await css('[data-testid="ai-toggle"]'));
  await waitFind(() => css('[data-testid="copilot-panel"]'));
  await sleep(500);
  await click(await css('[data-testid="copilot-explain"]'));
  await waitFind(() => xp(`//*[contains(., "Pensando")]`), 3000).catch(() => {});
  const explained = await waitEntry("display interface brief");
  expect(explained.includes("show ip interface brief"), `la explicación no cita el comando fallido: ${explained}`);
  expect(explained.includes("Huawei"), `el contexto no dice Huawei: ${explained}`);
  await shot("03-explicar-error");
  await click(await insertButton("display interface brief"));
  await sleep(600);
  let screen = await screenOf(0);
  expect(lastLine(screen) === "<LAB-HW01>display interface brief", `insertar debía dejar la línea escrita sin ejecutar; última línea: "${lastLine(screen)}"`);
  console.log("insertado sin ejecutar:", lastLine(screen));
  await shot("04-insertado-sin-enter");
  // Es el usuario quien pulsa Enter.
  await typeTerminal("\r");
  await waitPane(0, "GigabitEthernet0/0/1        up");

  // 4) Petición que cambia la configuración y corta servicio: riesgo y doble confirmación.
  await setInput(await css('[data-testid="copilot-input"]'), "apaga la GigabitEthernet0/0/2");
  await click(await css('[data-testid="copilot-ask"]'));
  await waitEntry("interface GigabitEthernet0/0/2");
  await waitFind(() => css('[data-testid="copilot-risk"][data-risk="destructive"]'));
  const shut = await insertButton("shutdown");
  await click(shut);
  await waitFind(() => xp(`//button[contains(., "¿Seguro? Insertar")]`));
  screen = await screenOf(0);
  expect(!lastLine(screen).endsWith("shutdown"), "un comando destructivo no se inserta al primer clic");
  await shot("05-destructivo-confirmar");
  await click(await insertButton("system-view"));
  await sleep(500);
  expect(lastLine(await screenOf(0)).endsWith("system-view"), "system-view debía quedar escrito");
  // Lo borramos (Ctrl+U) para no dejar la línea a medias.
  await typeTerminal("\u0015");

  // 5) Otra pestaña, otro fabricante: Cisco recibe sintaxis de Cisco.
  await quick(2251);
  await waitPane(1, "LAB-RT01>", 15000);
  await badge("cisco", "user");
  await setInput(await css('[data-testid="copilot-input"]'), "muestra las interfaces caídas");
  await click(await css('[data-testid="copilot-ask"]'));
  const cisco = await waitEntry("show ip interface brief | include down");
  expect(cisco.includes("Cisco"), `el contexto debía ser Cisco: ${cisco}`);
  await shot("06-cisco-interfaces-caidas");

  // 6) En inglés: la explicación del modelo también llega en inglés.
  await setInput(await css('footer select'), "en");
  await waitFind(() => xp(`//button[contains(., "Suggest commands")]`));
  await setInput(await css('[data-testid="copilot-input"]'), "show the version");
  await click(await css('[data-testid="copilot-ask"]'));
  await waitEntry("Shows the model and system version.");
  await shot("07-ingles");

  // 7) Apagar: se pide al motor soltar el modelo, se cierra el panel y no hay más tráfico.
  await click(await waitFind(() => xp(`//aside[@data-testid="copilot-panel"]//button[@title="Local AI"]`)));
  await click(await waitFind(() => css('[data-testid="ai-disable"]')));
  await waitFind(async () => {
    const t = await exec(`return document.querySelector('[data-testid="ai-state"]')?.innerText ?? ""`);
    if (t !== "Off") throw new Error(t);
  });
  await shot("08-apagada");
  await click(await css('div[role="dialog"] button[aria-label="Close"]'));
  st = await llmStats();
  expect(st.releases === 1, `al apagar se esperaba 1 petición de descarga del modelo, hubo ${st.releases}`);
  const before = st.requests;
  await typeTerminal("show version\r");
  await sleep(3000);
  st = await llmStats();
  expect(st.requests === before, `apagada siguió hablando con el motor (${before} → ${st.requests})`);
  expect(!(await exec(`return !!document.querySelector('[data-testid="copilot-panel"]')`)), "el copiloto debía cerrarse");
  console.log("IA apagada otra vez: modelo liberado y 0 peticiones nuevas en 3 s");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
