// E2E de la Fase 1 contra la app real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
import { writeFileSync, readdirSync, readFileSync } from "node:fs";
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
  const ta = await css(".ring-1 .xterm-helper-textarea");
  await type(ta, text);
}

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 820 }).catch(() => {});
  // Las aserciones usan los textos en español: fijar el idioma (si no, sale el del sistema).
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);
  await sleep(500);
  await shot("01-inicio");

  // 1) Crear la bóveda y una credencial.
  await click(await button("Bóveda bloqueada"));
  await click(await button("Desbloquear o crear"));
  const pw = await waitFind(() => css('input[placeholder="contraseña maestra"]'));
  await type(pw, "maestra-e2e-123");
  await type(await css('input[placeholder="repite la contraseña maestra"]'), "maestra-e2e-123");
  await click(await button("Crear"));
  await waitFind(() => xp(`//h3[contains(., "Añadir credencial")]`), 20000);
  await setInput(await labeled("Etiqueta"), "Laboratorio admin");
  await setInput(await labeled("Usuario (opcional)"), "admin");
  await setInput(await labeled("Contraseña"), "lab");
  await click(await button("Guardar en la bóveda"));
  await waitFind(() => xp(`//td[normalize-space(.)="Laboratorio admin"]`));
  await shot("02-boveda");
  await click(await css('button[aria-label="Cerrar"]'));

  // 2) Carpeta con credencial, log y color; sesión dentro que solo define host y puerto.
  await click(await button("+ carpeta"));
  await setInput(await labeled("Nombre"), "Laboratorio");
  await setInput(await labeled("Autenticación", "select"), "vault");
  const credSel = await labeled("Credencial", "select");
  const credId = await exec(`return arguments[0].options[1].value`, [{ [EL]: credSel }]);
  await setInput(credSel, credId);
  await exec(`document.querySelector('[data-testid="editor-log"]').open = true`);
  await setInput(await css('[data-testid="log-enabled"]'), "yes");
  await setInput(await labeled("Reconectar si se cae", "select"), "yes");
  await setInput(await waitFind(() => xp(`//label[span[normalize-space(.)="Color de pestaña"]]//input[not(@type="color")]`)), "#e11d48");
  await click(await button("Guardar"));
  const folder = await waitFind(() => xp(`//span[normalize-space(.)="Laboratorio"]/..`));
  await exec(`arguments[0].dispatchEvent(new MouseEvent("contextmenu", {bubbles: true, clientX: 80, clientY: 120}))`, [{ [EL]: folder }]);
  await click(await button("Nueva sesión aquí"));
  await setInput(await labeled("Nombre"), "rt-lab-01");
  await setInput(await labeled("Host o IP"), "127.0.0.1");
  await setInput(await labeled("Puerto"), "2222");
  await sleep(200);
  await shot("03-editor-herencia");
  await click(await button("Guardar"));
  const session = await waitFind(() => xp(`//span[normalize-space(.)="rt-lab-01"]/..`));

  // 3) Conectar: diálogo de llave de host (primera vez).
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", {bubbles: true}))`, [{ [EL]: session }]);
  await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
  await shot("04-llave-host");
  await click(await button("Confiar y guardar"));
  await waitScreen("LAB-RT01>");
  await typeTerminal("enable\r");
  await waitScreen("LAB-RT01#");
  await typeTerminal("conf t\r");
  await waitScreen("LAB-RT01(config)#");
  await sleep(600);
  await shot("05-sesion-config");

  // 4) Dividir: el segundo panel ya no pregunta por la llave (known_hosts).
  await exec(`window.dispatchEvent(new KeyboardEvent("keydown", {key: "D", ctrlKey: true, shiftKey: true, bubbles: true}))`);
  await sleep(300);
  const prompts = await exec(`return document.body.innerText.includes("Host desconocido")`);
  if (prompts) throw new Error("el segundo panel volvió a preguntar por la llave");
  const t0 = Date.now();
  while (((await screenText()).match(/LAB-RT01>/g) || []).length < 1 || (await exec(`return window.__termxScreens?.size ?? 0`)) < 2) {
    if (Date.now() - t0 > 10000) throw new Error("no abrió el segundo panel");
    await sleep(200);
  }
  await waitFind(async () => {
    const parts = (await screenText()).split("\n---\n");
    if (parts.length < 2 || !parts[1].includes("LAB-RT01>")) throw new Error("panel 2 sin prompt");
    return true;
  });
  await sleep(500);
  await shot("06-split");

  // 5) Paleta Ctrl+Shift+K con búsqueda difusa.
  await exec(`window.dispatchEvent(new KeyboardEvent("keydown", {key: "K", ctrlKey: true, shiftKey: true, bubbles: true}))`);
  const q = await waitFind(() => css('input[placeholder^="Buscar sesión"]'));
  await type(q, "rtlab");
  await waitFind(() => xp(`//li//span[normalize-space(.)="rt-lab-01"]`));
  await sleep(200);
  await shot("07-paleta");
  await type(q, "\uE00C"); // Escape

  // 6) Caída de red: el simulador muere → "conexión perdida" + reintento automático.
  const fs = await import("node:child_process");
  fs.execSync("pkill -f '[t]ermx-fake-device --persona cisco --port 2222' || true");
  await waitFind(() => xp(`//span[contains(., "conexión perdida")]`), 15000);
  await sleep(300);
  await shot("08-conexion-perdida");
  fs.execSync(`nohup ${FAKE} --persona cisco --port 2222 > /dev/null 2>&1 &`);
  // El simulador reinicia con otra llave de host: TermX debe avisar del cambio.
  await waitFind(() => xp(`//h2[contains(., "La llave del host cambió")]`), 20000);
  await sleep(300);
  await shot("09-llave-cambiada");
  await click(await button("Reemplazar y conectar"));
  await waitFind(async () => {
    const parts = (await screenText()).split("\n---\n");
    if (!parts.some((p) => (p.match(/LAB-RT01>/g) || []).length >= 2)) throw new Error("sin reconexión");
    return true;
  }, 20000);
  await sleep(500);
  await shot("10-reconectado");

  // Cambiar a inglés desde el selector de la barra de estado: la UI entera cambia al momento.
  await setInput(await css('footer select'), "en");
  await waitFind(() => xp(`//span[normalize-space(.)="Sessions"]`));
  await waitFind(() => xp(`//button[contains(., "Vault unlocked")]`));
  const lang = await exec(`return [document.documentElement.lang, localStorage.getItem("termx.lang")]`);
  if (lang.join() !== "en,en") throw new Error(`idioma no guardado: ${lang}`);
  await sleep(300);
  await shot("11-ingles");

  const logs = readdirSync(`${DATA}/logs`);
  console.log("logs:", logs);
  console.log(readFileSync(`${DATA}/logs/${logs.sort()[0]}`, "utf8").split("\n").slice(0, 8).join("\n"));
  console.log("known_hosts:", readFileSync(`${DATA}/known_hosts`, "utf8").trim());
  const vault = readFileSync(`${DATA}/vault.json`, "utf8");
  console.log("vault contiene 'Laboratorio admin' en claro:", vault.includes("Laboratorio admin"));
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
