// E2E de la pestaña nueva con línea de comando y la terminal local (tauri-driver). Ver e2e/README.md.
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

const tabs = () => exec(`return document.querySelectorAll('nav [data-testid="tab"]').length`);
const value = (el) => exec(`return arguments[0].value`, [{ [EL]: el }]);
const ENTER = "\uE007";
async function answerPassword(pw = "lab") {
  const input = await waitFind(() => xp(`//div[@role="dialog"][.//h2[contains(., "Contraseña") or contains(., "Password")]]//input[@type="password"]`), 15000);
  await type(input, pw + ENTER);
}
async function trustHostKey() {
  await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
  await click(await button("Confiar y guardar"));
}
async function setMode(mode) {
  await click(await waitFind(() => css('[data-testid="newtab-settings"]')));
  await click(await waitFind(() => css(`[data-testid="newtab-settings-panel"] [data-mode="${mode}"]`)));
  await sleep(200);
}
const closeModal = async () => click(await waitFind(() => css('[role="dialog"] button[aria-label="Cerrar"]')));

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 820 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); localStorage.removeItem("termx.newTab"); localStorage.removeItem("termx.recentCommands"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);

  // 1) Formulario + comando: el comando llena los campos y corrige usuario/host al revés.
  const cmd = await waitFind(() => css('[data-testid="cmd-input"]'));
  await type(cmd, "ssh 127.0.0.1@admin -p 2250");
  await waitFind(() => css('[data-testid="cmd-understood"][data-state="warn"]'));
  expect(await value(await css('input[placeholder="host o IP"]')) === "127.0.0.1", "host no sincronizado");
  expect(await value(await css('input[placeholder="usuario"]')) === "admin", "usuario no sincronizado");
  expect(await value(await css('input[aria-label="Puerto"]')) === "2250", "puerto no sincronizado");
  await sleep(300);
  await shot("01-formulario-comando");

  // Los campos reescriben el comando.
  await setInput(await css('input[aria-label="Puerto"]'), "2251");
  await waitFind(async () => {
    const v = await value(await css('[data-testid="cmd-input"]'));
    if (v !== "ssh admin@127.0.0.1 -p 2251") throw new Error(`comando: ${v}`);
    return v;
  });
  await setInput(await css('[data-testid="cmd-input"]'), "ssh admin@127.0.0.1 -p 2250");

  // 2) Enter en la línea de comando: sin contraseña escrita, se pregunta al conectar.
  await type(await css('[data-testid="cmd-input"]'), ENTER);
  await waitFind(() => xp(`//div[@role="dialog"]//input[@type="password"]`), 15000);
  await sleep(200);
  await shot("02-pide-contrasena");
  await answerPassword();
  await trustHostKey();
  await waitPane(0, "LAB-RT01>", 15000);
  expect(await tabs() === 1, "debía abrirse una pestaña");

  // 3) Modo "Línea de comando": recientes y sesión con Ctrl+Enter detrás.
  await click(await css('[data-testid="new-tab"]'));
  await setMode("command");
  await sleep(200);
  await shot("03-ajustes-pestana-nueva");
  await closeModal();
  await click(await css('[data-testid="new-tab"]'));
  const big = await waitFind(() => css('[data-testid="command-launcher"] [data-testid="cmd-input"]'));
  await waitFind(() => xp(`//div[@id="cmd-suggestions"]//span[contains(., "ssh admin@127.0.0.1 -p 2250")]`));
  await type(big, "telnet -l admin 127.0.0.1 2353");
  await waitFind(() => css('[data-testid="cmd-understood"][data-state="ok"]'));
  await sleep(200);
  await shot("04-barra-comando");
  await setInput(big, "");
  await type(big, "telnet 127.0.0.1 999999");
  await waitFind(() => css('[data-testid="cmd-understood"][data-state="error"]'));
  await setInput(big, "");
  await type(big, "telnet 127.0.0.1 2353");
  await type(big, ENTER);
  await waitScreen("Username:", 15000);
  expect(await tabs() === 2, "la sesión telnet debía abrir otra pestaña");

  // 4) Modo "Terminal local": shell del equipo; ssh escrito ahí se abre en una pestaña de TermX.
  await click(await css('[data-testid="new-tab"]'));
  await setMode("local");
  await closeModal();
  await click(await css('[data-testid="new-tab"]'));
  await waitFind(async () => { if (await tabs() !== 3) throw new Error("sin terminal local"); return true; });
  await sleep(1500);
  await typeTerminal("echo hola-$((40+2))\r");
  await waitScreen("hola-42", 10000);
  await typeTerminal("ssh admin@127.0.0.1 -p 2250");
  await waitFind(() => xp(`//div[@data-testid="local-hint"][contains(., "admin@127.0.0.1:2250")]`));
  await waitScreen("ssh admin@127.0.0.1 -p 2250");
  await sleep(200);
  await shot("05-terminal-local-intercepta");
  await typeTerminal("\r");
  await answerPassword();
  await waitScreen("LAB-RT01>", 15000);
  expect(await tabs() === 4, "ssh desde la terminal local debía abrir su propia pestaña");
  await sleep(300);
  await shot("06-sesion-desde-local");

  // 5) Inglés y vuelta al modo por defecto (no afecta a las demás E2E).
  await exec(`localStorage.setItem("termx.lang", "en"); localStorage.setItem("termx.newTab", JSON.stringify({ mode: "form", localShell: "", intercept: true, preview: true })); location.reload();`);
  await sleep(800);
  await waitFind(() => xp(`//h1[contains(., "Quick connect")]`), 20000);
  await type(await waitFind(() => css('[data-testid="cmd-input"]')), "serial COM3 9600");
  await waitFind(() => css('[data-testid="cmd-understood"][data-state="ok"]'));
  await sleep(300);
  await shot("07-ingles");
  await exec(`localStorage.setItem("termx.lang", "es")`);
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
