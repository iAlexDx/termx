// E2E del autocompletado: historial en un Cisco (sin canales extra), rutas por SFTP en Linux y terminal local.
// Ver e2e/README.md.
import { readFileSync, writeFileSync } from "node:fs";
import { execSync, spawn } from "node:child_process";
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


const CISCO = 2270;
const LINUX = 2271;
const SFTP_ROOT = "/tmp/termx-e2e-completion";
execSync(`rm -rf ${SFTP_ROOT} && mkdir -p ${SFTP_ROOT}/respaldos ${SFTP_ROOT}/etc`);
writeFileSync(`${SFTP_ROOT}/running-config.txt`, "hostname LAB\n");
writeFileSync(`${SFTP_ROOT}/.bash_history`, "systemctl status nginx\nexport TOKEN=abc123\nreboot\n");
const fakes = [
  spawn(FAKE, ["--persona", "cisco", "--port", String(CISCO), "--sftp-root", SFTP_ROOT], { stdio: "ignore" }),
  spawn(FAKE, ["--persona", "linux", "--port", String(LINUX), "--sftp-root", SFTP_ROOT], { stdio: "ignore" }),
];
const items = () => exec(`return [...document.querySelectorAll('[data-testid="completion"] [role=option]')].map(e => e.querySelector("span").textContent)`);
const ghost = () => exec(`return document.querySelector('[data-testid="completion-ghost"]')?.textContent ?? ""`);
async function waitTrue(fn, msg, ms = 10000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) { if (await fn()) return; await sleep(100); }
  throw new Error(`${msg}\nlista: ${JSON.stringify(await items())} gris: ${await ghost()}\n${await screenText()}`);
}
/** Escribe en el panel con el foco. */
async function keys(text) {
  await type(await css("[data-pane-focused] .xterm-helper-textarea"), text);
}
const lastLine = async (i) => (await screenOf(i)).trimEnd().split("\n").at(-1);
const RIGHT = "\uE014", DOWN = "\uE015", ESC = "\uE00C", CTRL_C = "\uE009c\uE000";
/** Comandos de Tauri que abren un canal SFTP, vistos por la UI. */
const sftpCalls = () => exec(`return window.__calls.filter(c => /^sftp_|^history_remote/.test(c))`);
async function connect(port) {
  await click(await css('[data-tool="connect"]'));
  await type(await waitFind(() => css('[data-testid="cmd-input"]')), `ssh ops@127.0.0.1 -p ${port}${ENTER}`);
  await answerPassword();
  await trustHostKey();
}

const sess = await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } });
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1400, height: 860 }).catch(() => {});
  await waitFind(() => css("#root header"), 20000);
  await exec(`localStorage.clear(); localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(600);
  await waitFind(() => css('[data-testid="empty"]'), 20000);
  // Registro de lo que la UI pide a Rust.
  await exec(`window.__calls = []; const f = window.fetch;
    window.fetch = (u, o) => { const m = /ipc\\.localhost\\/([^?]+)|^ipc:\\/\\/localhost\\/([^?]+)/.exec(String(u?.url ?? u)); if (m) window.__calls.push(decodeURIComponent(m[1] ?? m[2])); return f(u, o); };`);

  // 1) Cisco: lo ejecutado se ofrece; lo rechazado y lo que lleva claves, no.
  await connect(CISCO);
  await waitScreen("LAB-RT01>", 15000);
  await keys("show ip interface brief\r");
  await waitScreen("Loopback0");
  await keys("shwo clock\r");
  await waitScreen("Invalid input");
  await keys("enable\r");
  await waitScreen("LAB-RT01#");
  await keys("echo password lab123\r");
  await sleep(1200);
  await keys("sh");
  await waitTrue(async () => (await ghost()) === "ow ip interface brief", "sin texto gris en Cisco");
  expect((await items()).join() === "show ip interface brief", `lista: ${await items()}`);
  await shot("completion-01-cisco");
  await keys(RIGHT);
  await waitTrue(async () => (await lastLine(0)).endsWith("LAB-RT01#show ip interface brief"), "→ no insertó");
  await sleep(300);
  expect((await lastLine(0)).endsWith("brief"), "aceptar no debe ejecutar");
  await keys("\r");
  await sleep(1000);
  await keys("echo");
  await sleep(500);
  expect((await items()).length === 0, `se guardó una contraseña: ${await items()}`);
  await keys("\r");
  const saved = readFileSync(`${DATA}/history.json`, "utf8");
  expect(saved.includes("show ip interface brief") && !saved.includes("lab123") && !saved.includes("shwo"), `history.json: ${saved}`);
  expect((await exec("return window.__calls")).includes("history_add"), "el registro de llamadas no funciona");
  expect((await sftpCalls()).length === 0, `canal SFTP en un Cisco: ${await sftpCalls()}`);

  // 2) Linux: rutas y .bash_history por SFTP.
  await connect(LINUX);
  await waitPane(1, "lab-srv01", 15000);
  await sleep(500);
  await keys("cat r");
  await waitTrue(async () => (await items()).join() === "respaldos/,running-config.txt", "sin rutas en Linux");
  await keys(DOWN + DOWN);
  await shot("completion-02-linux-rutas");
  await keys(ENTER);
  await waitTrue(async () => (await lastLine(1)).endsWith("$ cat running-config.txt"), "Enter no insertó la ruta");
  await keys("\r");
  await sleep(300);
  await keys("sys");
  await waitTrue(async () => (await items()).includes("systemctl status nginx"), "sin historial remoto");
  await keys(ESC);
  await waitTrue(async () => (await items()).length === 0, "Esc no cierra");
  await keys("\r");
  await sleep(300);
  await keys("re");
  await waitTrue(async () => (await items()).includes("reboot"), "falta reboot en la lista");
  expect((await ghost()) === "", "un comando destructivo no debe salir en gris");
  await shot("completion-03-destructivo");
  await keys("\r");

  // 3) Terminal local: shell de verdad.
  await click(await css('[data-tool="local"], [aria-label="Pestaña nueva"], [title^="Pestaña nueva"]'));
  await sleep(2500);
  await keys("cd /tmp\r");
  await sleep(600);
  await keys(`ls ${SFTP_ROOT}/ru`);
  await waitTrue(async () => (await ghost()) === "nning-config.txt", "sin rutas en la terminal local");
  await keys("\uE004");
  await waitTrue(async () => (await lastLine(2)).endsWith("/running-config.txt"), "Tab ya no llega a la shell");
  await shot("completion-04-local");
  await keys(CTRL_C);

  // 4) Apagado: ni lista ni historial.
  await exec(`document.querySelector('[data-pane-focused] .xterm-helper-textarea').blur()`);
  await click(await css('[data-view="settings"], [aria-label^="Ajustes"], [title^="Ajustes"]'));
  await click(await waitFind(() => css('[data-section="terminal"]')));
  await waitFind(() => css('[data-testid="set-completion"]'));
  await shot("completion-05-ajustes");
  await click(await css('[data-testid="set-completion"]'));
  await click(await css('[data-testid="completion-clear"]'));
  await waitTrue(() => readFileSync(`${DATA}/history.json`, "utf8") === '{"entries":[]}', "no se borró el historial");
  await click(await css('[data-testid="settings-done"]'));
  await keys("ls /t");
  await sleep(800);
  expect((await items()).length === 0, "apagado y sigue sugiriendo");
  console.log("OK autocompletado");
} catch (e) {
  await shot("completion-error").catch(() => {});
  throw e;
} finally {
  await wd("DELETE", s("")).catch(() => {});
  fakes.forEach((f) => f.kill());
}
