// E2E de los logs de sesión personalizables contra la app real (tauri-driver +
// WebKitWebDriver). Ajuste global → carpeta → sesión, plantilla de nombre al estilo Xshell,
// regex sobre el nombre y formato del archivo. Ver e2e/README.md.
import { writeFileSync, readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";
import { mkdirSync } from "node:fs";

const ROOT = resolve(fileURLToPath(import.meta.url), "../../../..");
const SHOTS = process.env.SHOTS ?? "/tmp/termx-e2e/logging";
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
  const ta = await css(".ring-1 .xterm-helper-textarea");
  await type(ta, text);
}


const tid = (id) => waitFind(() => css(`[data-testid="${id}"]`));
const openLogSection = () => exec(`document.querySelector('[data-testid="editor-log"]').open = true`);
const pad = (n) => String(n).padStart(2, "0");
const now = new Date();
const ymd = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}`;

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 900 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);

  // Bóveda y credencial para el simulador (admin / lab).
  await click(await button("Bóveda bloqueada"));
  await click(await button("Desbloquear o crear"));
  await type(await waitFind(() => css('input[placeholder="contraseña maestra"]')), "maestra-e2e-123");
  await type(await css('input[placeholder="repite la contraseña maestra"]'), "maestra-e2e-123");
  await click(await button("Crear"));
  await waitFind(() => xp(`//h3[contains(., "Añadir credencial")]`), 20000);
  await setInput(await labeled("Etiqueta"), "Laboratorio admin");
  await setInput(await labeled("Usuario (opcional)"), "admin");
  await setInput(await labeled("Contraseña"), "lab");
  await click(await button("Guardar en la bóveda"));
  await waitFind(() => xp(`//td[normalize-space(.)="Laboratorio admin"]`));
  await click(await css('button[aria-label="Cerrar"]'));

  // 1) Ajuste global: registrar todo, plantilla con subcarpetas y marca de tiempo corta.
  await click(await tid("logs-toggle"));
  await tid("log-fields");
  await setInput(await tid("log-enabled"), "yes");
  await setInput(await tid("log-fileName"), "%f/%n_%Y-%m-%d_%t.log");
  await setInput(await tid("log-timestampFormat"), "[%h:%M:%s.%l] ");
  await sleep(500);
  const p1 = await exec(`return document.querySelector('[data-testid="log-preview-path"]').textContent`);
  if (!/Clientes\/ACME\/rt-core-01_\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d\.log$/.test(p1)) throw new Error(`vista previa global: ${p1}`);
  await shot("01-logs-global");

  // Regex mal escrita: la vista previa lo dice y no se guarda.
  await setInput(await tid("log-nameRegex"), "(");
  await waitFind(() => xp(`//*[@data-testid="log-preview"]//*[contains(., "regex del nombre del log no es válida")]`));
  await shot("02-regex-invalida");
  await click(await tid("log-save"));
  await waitFind(() => xp(`//div[@role="dialog"]//p[contains(., "no es válida")]`));
  await setInput(await tid("log-nameRegex"), "");
  await click(await tid("log-save"));
  await tid("log-saved");
  await click(await css('button[aria-label="Cerrar"]'));

  // 2) Carpeta: su propia plantilla y una regex que cambia la IP por un nombre.
  await click(await button("+ carpeta"));
  await setInput(await labeled("Nombre"), "Clientes");
  await setInput(await labeled("Autenticación", "select"), "vault");
  const credSel = await labeled("Credencial", "select");
  const credId = await exec(`return arguments[0].options[1].value`, [{ [EL]: credSel }]);
  await setInput(credSel, credId);
  await openLogSection();
  await setInput(await tid("log-fileName"), "%f/%H/%n_%Y%m%d.log");
  await setInput(await tid("log-regexMode"), "own");
  await setInput(await tid("log-nameRegex"), String.raw`127\.0\.0\.1`);
  await setInput(await tid("log-nameReplace"), "lab-local");
  await click(await button("Guardar"));
  const folder = await waitFind(() => xp(`//span[normalize-space(.)="Clientes"]/..`));

  // 3) Sesión dentro: hereda lo anterior y solo cambia fin de línea y archivo existente.
  await exec(`arguments[0].dispatchEvent(new MouseEvent("contextmenu", {bubbles: true, clientX: 80, clientY: 120}))`, [{ [EL]: folder }]);
  await click(await button("Nueva sesión aquí"));
  await setInput(await labeled("Nombre"), "rt-lab-01");
  await setInput(await labeled("Host o IP"), "127.0.0.1");
  await setInput(await labeled("Puerto"), "2222");
  await openLogSection();
  await setInput(await tid("log-lineEnding"), "crlf");
  await setInput(await tid("log-onExists"), "append");
  await sleep(500);
  const p2 = await exec(`return document.querySelector('[data-testid="log-preview-path"]').textContent`);
  if (!p2.endsWith(`Clientes/lab-local/rt-lab-01_${ymd}.log`)) throw new Error(`vista previa sesión: ${p2}`);
  await exec(`document.querySelector('[data-testid="editor-log"]').scrollIntoView({block: "start"})`);
  await sleep(200);
  await shot("03-editor-sesion-hereda");
  await click(await button("Guardar"));
  const session = await waitFind(() => xp(`//span[normalize-space(.)="rt-lab-01"]/..`));

  // 4) Conectar y comprobar el archivo real.
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", {bubbles: true}))`, [{ [EL]: session }]);
  await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
  await click(await button("Confiar y guardar"));
  await waitScreen("LAB-RT01>");
  await typeTerminal("show version\r");
  await sleep(1200);
  await shot("04-sesion-con-log");
  const file = `${DATA}/logs/Clientes/lab-local/rt-lab-01_${ymd}.log`;
  let text = "";
  for (let i = 0; i < 50 && !text.includes("show version"); i++) {
    try { text = readFileSync(file, "utf8"); } catch { /* aún no */ }
    await sleep(100);
  }
  if (!text.includes("show version")) throw new Error(`log sin la salida: ${file}\n${text}`);
  if (!text.includes("\r\n")) throw new Error("el log no usa CRLF");
  const lines = text.split("\r\n").filter((l) => l);
  const bad = lines.filter((l) => !/^\[\d\d:\d\d:\d\d\.\d{3}\] /.test(l));
  if (bad.length) throw new Error(`líneas sin la marca corta: ${JSON.stringify(bad.slice(0, 3))}`);
  writeFileSync(`${SHOTS}/log-ejemplo.txt`, text);
  console.log("log OK:", file);

  // 5) Inglés.
  await exec(`localStorage.setItem("termx.lang", "en"); location.reload();`);
  await sleep(800);
  await click(await tid("logs-toggle"));
  await tid("log-preview-path");
  await sleep(400);
  await shot("05-ingles");
  console.log("OK");
} finally {
  await wd("DELETE", `/session/${sid}`).catch(() => {});
}
