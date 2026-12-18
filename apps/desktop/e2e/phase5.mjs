// E2E de la Fase 5 (licencias, scripts, exportación de la bóveda y actualizador) contra la app
// real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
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
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, readFileSync, rmSync } from "node:fs";
import { devLicense } from "./license.mjs";

// ── Servidor de actualizaciones local: latest.json firmado con una llave de pruebas ─────────
// tauri-driver debe arrancar con TERMX_UPDATER_PUBKEY=<llave pública> y
// TERMX_UPDATER_ENDPOINT=http://127.0.0.1:8765/latest.json (solo valen en depuración).
const UPD_DIR = process.env.UPD_DIR ?? "/tmp/termx-e2e-updater";
const pkg = `${UPD_DIR}/TermX_0.2.0_amd64.AppImage`;
let updates = 0;
const server = existsSync(`${pkg}.sig`) ? createServer((req, res) => {
  if (req.url === "/latest.json") {
    updates++;
    res.setHeader("content-type", "application/json");
    res.end(JSON.stringify({
      version: "0.2.0",
      notes: "Scripts con plantillas por fabricante.\nCorrecciones en el panel SFTP.",
      pub_date: "2027-09-01T10:00:00Z",
      platforms: { "linux-x86_64": { url: "http://127.0.0.1:8765/pkg", signature: readFileSync(`${pkg}.sig`, "utf8").trim() } },
    }));
  } else { res.statusCode = 404; res.end(); }
}).listen(8765, "127.0.0.1") : null;

// Empezar sin licencia (Free) y sin bóveda.
rmSync(DATA, { recursive: true, force: true });

const dialog = (title) => waitFind(() => xp(`//div[@role="dialog" and @aria-label="${title}"]`));
async function answerPrompt(title, value) {
  const input = await waitFind(() => xp(`(//div[@role="dialog" and @aria-label="${title}"])[last()]//input`));
  await setInput(input, value);
  await click(await waitFind(() => xp(`(//div[@role="dialog" and @aria-label="${title}"])[last()]//button[@type="submit"]`)));
  await sleep(200);
}
const text = (q) => exec(`return document.querySelector(arguments[0])?.innerText ?? ""`, [q]);
async function waitText(q, needle, ms = 15000) {
  return waitFind(async () => {
    const t = await text(q);
    if (!t.includes(needle)) throw new Error(`${q} sin "${needle}": ${t}`);
    return t;
  }, ms);
}

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 820 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);

  // 1) Free: la sesión funciona, Multi-Exec y scripts se ven pero piden Pro.
  await waitText('[data-testid="license-toggle"]', "FREE");
  await quick(2260);
  await waitPane(0, "LAB-RT01>", 15000);
  await click(await button("Multi-Exec"));
  await waitFind(() => css('[data-testid="multiexec-bar"] [data-testid="needs-pro"]'));
  await click(await css('[data-testid="scripts-toggle"]'));
  await waitFind(() => css('[data-testid="scripts-panel"] [data-testid="needs-pro"]'));
  expect(await exec(`return document.querySelector('[data-testid="script-run"]').disabled`), "en Free no se puede ejecutar un script");
  await sleep(300);
  await shot("01-free-avisos-pro");
  await click(await button("Multi-Exec"));

  // 2) Licencia: una alterada se rechaza; la buena activa Pro al momento, sin reiniciar.
  await click(await css('[data-testid="license-toggle"]'));
  await waitFind(() => css('[data-testid="license-panel"]'));
  await sleep(200);
  await shot("02-licencia-free");
  const good = devLicense(ROOT, ["--email", "noc@laboratorio.example", "--expires", "2028-12-31", "--updates-until", "2027-06-30"]);
  const [p, body, sig] = good.split(".");
  const json = JSON.parse(Buffer.from(body, "base64url").toString());
  json.tier = "enterprise";
  const forged = [p, Buffer.from(JSON.stringify(json)).toString("base64url"), sig].join(".");
  const area = await css('textarea[aria-label="Texto de la licencia"]');
  await setInput(area, forged);
  await click(await button("Activar"));
  await waitText('[data-testid="license-panel"]', "La firma de la licencia no es válida");
  await waitText('[data-testid="license-tier"]', "FREE");
  console.log("licencia alterada (pro → enterprise) rechazada");
  await setInput(area, good);
  await click(await button("Activar"));
  await waitText('[data-testid="license-tier"]', "PRO");
  await waitText('[data-testid="license-panel"]', "Laboratorio E2E");
  expect((await exec(`return document.querySelector('[data-testid="feature-scripting"]').className`)).includes("emerald"), "scripts habilitados");
  expect(!(await exec(`return document.querySelector('[data-testid="feature-sso"]').className`)).includes("emerald"), "SSO no es Pro");
  expect(readFileSync(`${DATA}/license.key`, "utf8").trim() === good, "license.key guardada tal cual");

  // 3) Actualizador: al arrancar ya encontró 0.2.0; la licencia no la cubre (publicada después).
  if (server) {
    await waitText('[data-testid="update-available"]', "Nueva versión 0.2.0");
    await waitText('[data-testid="update-available"]', "con esta funcionarías en Free");
    expect(updates >= 1, "la app debía consultar latest.json");
    console.log(`actualizador: ${updates} consulta(s) a latest.json, 0.2.0 encontrada y avisada como no cubierta`);
  }
  await exec(`document.querySelector('[data-testid="updates"]').scrollIntoView({ block: "end" })`);
  await sleep(200);
  await shot("03-licencia-pro-actualizacion");
  await click(await css('div[role="dialog"] button[aria-label="Cerrar"]'));
  await waitText('[data-testid="license-toggle"]', "PRO");

  // 4) Scripts: Lua con paginación y Python, contra el Cisco simulado.
  await waitFind(async () => {
    if (await exec(`return !!document.querySelector('[data-testid="scripts-panel"] [data-testid="needs-pro"]')`)) throw new Error("sigue pidiendo Pro");
  });
  await typeTerminal("enable\r");
  await waitPane(0, "LAB-RT01#");
  const fileSelect = await css('select[aria-label="Script"]');
  await setInput(fileSelect, "interfaces-caidas.lua");
  await waitText('[data-testid="script-editor"]', "termx.cmd", 5000).catch(() => {});
  await waitFind(async () => {
    const v = await exec(`return document.querySelector('[data-testid="script-editor"]').value`);
    if (!v.includes("termx.cmd")) throw new Error("editor vacío");
  });
  await click(await css('[data-testid="script-run"]'));
  await waitText('[data-testid="script-log"]', "Terminado", 20000);
  const luaLog = await text('[data-testid="script-log"]');
  expect(luaLog.includes("Equipo: LAB-RT01 (cisco)"), `log Lua: ${luaLog}`);
  expect(luaLog.includes("GigabitEthernet0/2") && luaLog.includes("1 interfaces caídas"), `log Lua: ${luaLog}`);
  await sleep(200);
  await shot("04-script-lua");
  await setInput(fileSelect, "version.py");
  await waitFind(async () => {
    const v = await exec(`return document.querySelector('[data-testid="script-editor"]').value`);
    if (!v.includes("import termx")) throw new Error("editor sin version.py");
  });
  await click(await css('[data-testid="script-run"]'));
  await waitText('[data-testid="script-log"]', "Terminado", 20000);
  const pyLog = await text('[data-testid="script-log"]');
  expect(pyLog.includes("LAB-RT01: 7 líneas") && pyLog.includes("Cisco IOS XE Software"), `log Python: ${pyLog}`);
  expect(!pyLog.includes("More"), "el script no debe ver el paginador");
  await waitPane(0, "Processor board ID FOC2236X0AB");
  await sleep(200);
  await shot("05-script-python");
  // Detener un script que espera.
  await exec(`document.querySelector('[data-testid="script-editor"]').focus()`);
  await setInput(await css('[data-testid="script-editor"]'), "import termx\nprint('esperando…')\ntermx.wait(120)\n");
  await click(await css('[data-testid="script-run"]'));
  await waitText('[data-testid="script-log"]', "esperando", 10000);
  await click(await css('[data-testid="script-cancel"]'));
  await waitText('[data-testid="script-log"]', "Detenido", 5000);
  console.log("scripts: Lua y Python contra Cisco con paginación; cancelación inmediata");
  await click(await css('[data-testid="scripts-toggle"]'));

  // 5) Multi-Exec ya es Pro.
  await click(await button("Multi-Exec"));
  expect(!(await exec(`return !!document.querySelector('[data-testid="multiexec-bar"] [data-testid="needs-pro"]')`)), "Multi-Exec sigue pidiendo Pro");
  await click(await button("Multi-Exec"));

  // 6) Bóveda: exportar a un archivo portable y volver a importarlo (fusiona sin duplicar).
  await click(await button("Bóveda bloqueada"));
  await click(await button("Desbloquear o crear"));
  await type(await waitFind(() => css('input[placeholder="contraseña maestra"]')), "maestra-e2e-123");
  await type(await css('input[placeholder="repite la contraseña maestra"]'), "maestra-e2e-123");
  await click(await button("Crear"));
  await waitFind(() => xp(`//h3[contains(., "Añadir credencial")]`), 20000);
  await setInput(await labeled("Etiqueta"), "Core MPLS");
  await setInput(await labeled("Usuario (opcional)"), "netops");
  await setInput(await labeled("Contraseña"), "s3creto-core");
  await click(await button("Guardar en la bóveda"));
  await waitFind(() => xp(`//td[normalize-space(.)="Core MPLS"]`));
  const exportPath = "/tmp/termx-e2e-export.termx-vault";
  rmSync(exportPath, { force: true });
  await exec(`window.__termxNextPath = arguments[0]`, [exportPath]);
  await click(await button("Exportar…"));
  await answerPrompt("Exportar la bóveda", "frase-portable-1");
  await answerPrompt("Exportar la bóveda", "frase-portable-1");
  await waitText('[data-testid="vault-info"]', "1 credenciales exportadas", 20000);
  const exported = readFileSync(exportPath, "utf8");
  expect(exported.includes("termx-vault-export") && !exported.includes("s3creto-core") && !exported.includes("Core MPLS"), "la exportación no debe llevar nada en claro");
  await exec(`window.__termxNextPath = arguments[0]`, [exportPath]);
  await click(await button("Importar…"));
  await dialog("Importar credenciales");
  await answerPrompt("Importar credenciales", "frase-portable-1");
  await waitText('[data-testid="vault-info"]', "0 nuevas, 0 actualizadas, 1 sin cambios", 20000);
  await sleep(200);
  await shot("06-boveda-exportar-importar");
  await click(await css('div[role="dialog"] button[aria-label="Cerrar"]'));
  console.log("bóveda: exportada cifrada (sin texto en claro) y reimportada sin duplicar");

  // 7) Inglés.
  await setInput(await css('select[aria-label="Idioma"]'), "en");
  await click(await css('[data-testid="license-toggle"]'));
  await waitText('[data-testid="license-panel"]', "Licensed to Laboratorio E2E");
  await sleep(300);
  await shot("07-ingles-licencia");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
  server?.close();
}
