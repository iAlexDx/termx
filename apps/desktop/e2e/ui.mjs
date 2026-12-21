// E2E de la interfaz nueva (columna de iconos, Ajustes, árbol con círculos, REC, SFTP, Transferencias).
// Ver e2e/README.md.
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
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


const PORT = 2260;
const SFTP_ROOT = "/tmp/termx-e2e-ui-sftp";
const HOME = process.env.HOME ?? "/root";
execSync(`rm -rf ${SFTP_ROOT} && mkdir -p ${SFTP_ROOT} && printf 'hostname LAB-RT01\\n' > ${SFTP_ROOT}/running-config.txt`);
writeFileSync(`${HOME}/termx-e2e-subir.txt`, "subido desde Transferencias\n");
const startFake = () => spawn(FAKE, ["--persona", "cisco", "--port", String(PORT), "--sftp-root", SFTP_ROOT], { stdio: "ignore" });
let fake = startFake();
const attr = (q, a) => exec(`return document.querySelector(arguments[0])?.getAttribute(arguments[1]) ?? null`, [q, a]);
const exists = (q) => exec(`return !!document.querySelector(arguments[0])`, [q]);
async function waitTrue(fn, msg, ms = 10000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) { if (await fn()) return; await sleep(150); }
  throw new Error(msg);
}

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1400, height: 860 }).catch(() => {});
  await waitFind(() => css("#root header"), 20000);
  await exec(`localStorage.clear(); localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(600);
  await waitFind(() => css('[data-testid="empty"]'), 20000);
  expect(!(await exists('[data-dock="sftp"]')), "SFTP no debe verse sin sesión SSH");
  expect(!(await exists('[data-view="sftp"]')) && !(await exists('[data-view="scripts"]')), "SFTP y Scripts ya no van en la barra de actividades");
  await shot("ui-01-inicio");

  // 1) Conectar → "Nueva conexión" con "Guardar en el árbol" y sin nombre.
  await click(await css('[data-tool="connect"]'));
  await type(await waitFind(() => css('[data-testid="cmd-input"]')), `ssh admin@127.0.0.1 -p ${PORT}`);
  await click(await css('[data-testid="quick-save"]'));
  await click(await button("Guardar y conectar"));
  await answerPassword();
  await trustHostKey();
  await waitScreen("LAB-RT01", 15000);

  // 2) Nombre automático: la sesión guardada como "127.0.0.1" pasa a llamarse LAB-RT01.
  await waitTrue(() => exec(`return [...document.querySelectorAll('[role=treeitem][data-kind=session]')].some(e => e.textContent.includes("LAB-RT01"))`),
    "el árbol no tomó el nombre del prompt");
  await waitTrue(async () => (await attr('[role=treeitem][data-kind=session] [data-status]', "data-status")) === "up", "el círculo no está verde");
  expect((await exec(`return document.querySelector('[data-testid=tab]').textContent`)).includes("LAB-RT01"), "la pestaña no tomó el nombre");

  // 3) REC: solo mientras se graba.
  expect(!(await exists('[data-testid="rec"]')), "REC no debe verse sin grabar");
  await click(await css('[data-tool="log"]'));
  await waitFind(() => css('[data-testid="rec"]'));
  await typeTerminal("show version\r");
  await sleep(800);
  await shot("ui-02-sesion-rec");
  await click(await css('[data-tool="log"]'));
  await waitTrue(async () => !(await exists('[data-testid="rec"]')), "REC sigue visible tras parar");
  const logs = readdirSync(`${DATA}/logs`).filter((f) => f.includes("LAB-RT01") || f.includes("127.0.0.1"));
  expect(logs.length > 0, `no se creó el log en ${DATA}/logs`);
  await sleep(300);
  const logText = readFileSync(`${DATA}/logs/${logs[0]}`, "utf8");
  expect(logText.includes("show version") && logText.includes("log detenido"), `log incompleto:\n${logText}`);

  // 4) SFTP aparece en la franja bajo la terminal con la sesión SSH conectada.
  await waitFind(() => xp(`//*[@data-testid="sftp-hint"][contains(., "SFTP conectado")]`));
  await click(await waitFind(() => css('[data-testid="session-tools"] [data-dock="sftp"]')));
  await waitFind(() => xp(`//*[@data-testid="sftp-panel"]//*[contains(., "running-config.txt")]`), 10000);
  await sleep(300);
  await shot("ui-03-sftp");

  // 4a) Bordes arrastrables: el panel crece 60 px hacia arriba y el doble clic lo restablece.
  const dockH = () => exec(`return document.querySelector('[data-testid="dock"]').getBoundingClientRect().height`);
  expect(Math.round(await dockH()) === 250, `alto inicial del panel: ${await dockH()}`);
  await exec(`const h = document.querySelector('[data-testid="dock-resize"]'); const r = h.getBoundingClientRect();
    const o = (t, y) => new MouseEvent(t, { bubbles: true, clientX: r.left + 50, clientY: y });
    h.dispatchEvent(o("mousedown", r.top)); window.dispatchEvent(o("mousemove", r.top - 60)); window.dispatchEvent(o("mouseup", r.top - 60));`);
  await waitTrue(async () => Math.round(await dockH()) === 310, "el borde del panel no cambió el alto");
  await exec(`document.querySelector('[data-testid="dock-resize"]').dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`);
  await waitTrue(async () => Math.round(await dockH()) === 250, "el doble clic no restableció el alto");
  await exec(`const h = document.querySelector('[data-testid="sidebar-resize"]'); const r = h.getBoundingClientRect();
    const o = (t, x) => new MouseEvent(t, { bubbles: true, clientX: x, clientY: r.top + 50 });
    h.dispatchEvent(o("mousedown", r.left)); window.dispatchEvent(o("mousemove", r.left + 1000)); window.dispatchEvent(o("mouseup", r.left + 1000));`);
  await waitTrue(async () => Math.round(await exec(`return document.querySelector('[data-testid="sidebar"]').getBoundingClientRect().width`)) === 560, "la barra lateral no llegó a 560 px");
  await exec(`document.querySelector('[data-testid="sidebar-resize"]').dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`);

  // 4c) Menú contextual clásico del árbol: sin cabecera y la acción por defecto en negrita.
  await exec(`const r = document.querySelector('[role=treeitem] [data-kind="session"], [role=treeitem][data-kind="session"]') ?? document.querySelector('[role=treeitem]');
    const b = r.getBoundingClientRect(); r.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: b.left + 40, clientY: b.top + 10 }));`);
  await waitFind(() => css('[role=menu] [role=menuitem]'));
  expect(await exec(`return document.querySelector('[role=menu] [role=menuitem]').className.includes("font-semibold")`), "la primera opción no va en negrita");
  await shot("ui-03c-menu");
  await exec(`document.querySelector('[role=menu]').parentElement.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }))`);

  // 4d) Editor de scripts: nuevo script, Lua → Python cambia extensión y plantilla.
  await click(await css('[data-testid="session-tools"] [data-dock="scripts"]'));
  await click(await waitFind(() => css('[data-testid="script-new"]')));
  await waitFind(() => css('[data-testid="script-editor"]'));
  await setInput(await css('[data-testid="script-lang"]'), "python");
  await waitTrue(async () => (await value(await css('[data-testid="script-name"]'))) === "nuevo.py", "no cambió la extensión");
  expect((await value(await css('[data-testid="script-editor"]'))).includes("import termx"), "no cambió la plantilla");
  await sleep(200);
  await shot("ui-03e-editor-script");
  await click(await button("Cancelar"));
  await click(await css('[data-testid="dock-close"]'));

  // 4e) Vista dividida dentro de UNA pestaña con sesiones ya abiertas.
  const tabsBefore = await tabs();
  const labTab = await exec(`return [...document.querySelectorAll('nav [data-testid="tab"]')].findIndex((x) => x.getAttribute("aria-selected") === "true")`);
  const selectTab = (i) => exec(`document.querySelectorAll('nav [data-testid="tab"]')[arguments[0]].querySelector("button").click()`, [i]);
  // Sin otra sesión abierta, Dividir avisa y no crea paneles vacíos.
  await click(await css('[data-tool="split"]'));
  await click(await waitFind(() => css('[data-split="right"]')));
  await waitFind(() => xp(`//*[@data-testid="status"][contains(., "Abre otra sesión primero")]`));
  expect(!(await exists('[data-testid="pane-picker"]')), "no debe crear un panel vacío sin sesiones");
  // Con una terminal local abierta en otra pestaña, el panel vacío la ofrece y la mueve aquí.
  await click(await css('[data-testid="new-tab"]'));
  await waitTrue(async () => (await tabs()) === tabsBefore + 1, "no se abrió la terminal local");
  await sleep(1500);
  await selectTab(labTab);
  await click(await css('[data-tool="split"]'));
  await click(await waitFind(() => css('[data-split="right"]')));
  await click(await waitFind(() => css('[data-testid="pick-open"]')));
  await waitTrue(async () => (await tabs()) === tabsBefore, "la sesión no se movió a la vista dividida");
  await waitFind(() => xp(`//nav//*[@data-testid="tab"][contains(., "+1 · dividida")]`));
  await sleep(800);
  await shot("ui-03d-dividida");
  // Paneles que se mueven: arrastrar la cabecera del primero sobre el segundo los intercambia.
  const headerNames = () => exec(`return [...document.querySelectorAll('[data-testid="pane"]:not(.hidden) [data-testid="pane-header"] .font-medium')].map((x) => x.textContent)`);
  const before = await headerNames();
  const dragFirstOntoSecond = () => exec(`const hs = document.querySelectorAll('[data-testid="pane"]:not(.hidden) [data-testid="pane-header"]');
    const a = hs[0].getBoundingClientRect(), b = hs[1].parentElement.getBoundingClientRect();
    hs[0].querySelector(".font-medium").dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0, clientX: a.left + 60, clientY: a.top + 10 }));
    window.dispatchEvent(new MouseEvent("mousemove", { clientX: b.left + b.width / 2, clientY: b.top + b.height / 2 }));
    window.dispatchEvent(new MouseEvent("mousemove", { clientX: b.left + b.width / 2 + 2, clientY: b.top + b.height / 2 }));
    window.dispatchEvent(new MouseEvent("mouseup", { clientX: b.left + b.width / 2, clientY: b.top + b.height / 2 }));`);
  await dragFirstOntoSecond();
  await waitTrue(async () => JSON.stringify(await headerNames()) === JSON.stringify([...before].reverse()), "los paneles no se intercambiaron");
  // Separador: arrastrarlo cambia el ancho (mínimo 12 %); doble clic los deja iguales.
  const firstW = () => exec(`return Math.round([...document.querySelectorAll('[data-testid="pane"]')].filter((x) => !x.classList.contains("hidden"))[0].getBoundingClientRect().width)`);
  const w0 = await firstW();
  await exec(`const d = document.querySelector('[data-testid="pane-divider"]'); const r = d.getBoundingClientRect();
    d.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientX: r.left, clientY: r.top + 50 }));
    window.dispatchEvent(new MouseEvent("mousemove", { clientX: r.left + 5000, clientY: r.top + 50 }));
    window.dispatchEvent(new MouseEvent("mouseup", { clientX: r.left + 5000, clientY: r.top + 50 }));`);
  await waitTrue(async () => (await firstW()) > w0 * 1.5, "el separador no cambió el tamaño");
  await shot("ui-03g-separador");
  await exec(`document.querySelector('[data-testid="pane-divider"]').dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`);
  await waitTrue(async () => Math.abs((await firstW()) - w0) <= 2, "el doble clic no igualó los paneles");
  await dragFirstOntoSecond();
  await waitTrue(async () => JSON.stringify(await headerNames()) === JSON.stringify(before), "no volvieron a su sitio");
  // La × de la pestaña dividida abre un menú: Separar en pestañas (por defecto).
  await exec(`document.querySelector('nav [data-testid="tab"][aria-selected="true"] [data-testid="tab-close"]').click()`);
  await click(await waitFind(() => css('[data-close="separate"]')));
  await waitTrue(async () => (await tabs()) === tabsBefore + 1, "Separar en pestañas no separó");
  await selectTab(tabsBefore);
  await exec(`document.querySelector('nav [data-testid="tab"][aria-selected="true"] [data-testid="tab-close"]').click()`);
  await waitTrue(async () => (await tabs()) === tabsBefore, "no se cerró la pestaña de la terminal local");
  await selectTab(labTab);
  await waitFind(() => xp(`//nav//*[@data-testid="tab"][@aria-selected="true"]//*[@data-dot="up"]`));

  // 4f) Pegar varias líneas pide confirmación mostrando el texto (como MobaXterm).
  await exec(`const ta = document.querySelector('[data-pane-focused] textarea'); ta.focus();
    const dt = new DataTransfer(); dt.setData("text/plain", "show clock\\nshow version\\n");
    ta.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));`);
  await waitFind(() => xp(`//*[@data-testid="paste-confirm"]//pre[contains(., "show clock")]`));
  await sleep(200);
  await shot("ui-03f-pegar");
  await click(await css('[data-testid="paste-ok"]'));
  await waitTrue(async () => !(await exists('[data-testid="paste-confirm"]')), "el diálogo de pegar no se cerró");

  // 4b) Scripts en la misma franja: tarjetas con descripción, "Ejecutar en <sesión>" y registro a la derecha.
  await click(await css('[data-testid="session-tools"] [data-dock="scripts"]'));
  await waitFind(() => xp(`//*[@data-script="interfaces-caidas.lua"]//*[contains(., "interfaces caídas")]`), 10000);
  await waitFind(() => xp(`//*[@data-script="version.py"]//*[@data-testid="script-run"][contains(., "Ejecutar en")]`));
  expect(await exists('[data-testid="script-log"]'), "falta el registro de scripts");
  await sleep(300);
  await shot("ui-03b-scripts");
  await click(await css('[data-script="interfaces-caidas.lua"] [data-testid="script-edit"]'));
  await waitTrue(async () => (await value(await waitFind(() => css('[data-testid="script-editor"]')))).includes("termx.session()"), "el editor no cargó el script");
  await click(await button("Cancelar"));
  await click(await css('[data-testid="dock-close"]'));
  await waitTrue(async () => !(await exists('[data-testid="dock"]')), "el panel no se cerró");

  // 4g) Importar sesiones en lote desde un CSV: vista previa con estados, carpetas nuevas.
  writeFileSync("/tmp/termx-e2e-import.csv", "Nombre;Host o IP;Protocolo;Puerto;Usuario;Autenticación;Credencial de la bóveda;Fabricante;Carpeta;Etiquetas;Notas\n"
    + "edge-01;10.99.0.1;SSH;22;admin;Contraseña;;Cisco IOS;Cliente E2E / Sitio A;core;\n"
    + ";10.99.0.2;Telnet;23;;;;MikroTik RouterOS;;;\n"
    + "repetida;127.0.0.1;SSH;2260;;;;;;;\n"
    + "mala;;SSH;;;;;;;;\n");
  await click(await css('[data-testid="tree-import"]'));
  await waitFind(() => css('[data-testid="import-dialog"]'));
  await exec(`return window.__termxImportFile("/tmp/termx-e2e-import.csv")`);
  await waitFind(() => css('[data-testid="import-preview"] tr[data-status="exists"]'));
  expect((await exec(`return document.querySelectorAll('[data-testid="import-preview"] tr[data-status="ready"]').length`)) === 2, "deben quedar 2 filas listas");
  expect(await exists('[data-testid="import-preview"] tr[data-status="error"]'), "falta la fila con error");
  await sleep(200);
  await shot("ui-03h-importar");
  await click(await css('[data-testid="import-run"]'));
  await waitTrue(async () => !(await exists('[data-testid="import-dialog"]')), "el diálogo de importar no se cerró");
  await waitFind(() => xp(`//*[@role="treeitem"][contains(., "Cliente E2E")]`));
  await waitFind(() => xp(`//*[@role="treeitem"][contains(., "10.99.0.2")]`));
  // Renombrar en la misma fila: F2, escribir, Enter.
  const edge = await waitFind(() => xp(`//*[@role="treeitem"][contains(., "edge-01")]`));
  await click(edge);
  await exec(`arguments[0].dispatchEvent(new KeyboardEvent("keydown", { key: "F2", bubbles: true }))`, [{ [EL]: edge }]);
  const ren = await waitFind(() => css('[data-testid="tree-rename"]'));
  await setInput(ren, "edge-01-renombrado");
  await type(ren, ENTER);
  await waitFind(() => xp(`//*[@role="treeitem"][contains(., "edge-01-renombrado")]`));
  // Eliminar una carpeta con sesiones pide marcar la casilla.
  const folder = await waitFind(() => xp(`//*[@role="treeitem"][@data-kind="folder"][contains(., "Cliente E2E")]`));
  await exec(`arguments[0].dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }))`, [{ [EL]: folder }]);
  await waitFind(() => css('[data-testid="delete-dialog"]'));
  expect(await exec(`return document.querySelector('[data-testid="delete-ok"]').disabled`), "Eliminar debe esperar la casilla");
  await shot("ui-03i-eliminar");
  await click(await css('[data-testid="delete-ack"]'));
  await click(await css('[data-testid="delete-ok"]'));
  await waitTrue(async () => !(await exec(`return [...document.querySelectorAll('[role=treeitem]')].some((x) => x.textContent.includes("Cliente E2E"))`)), "la carpeta no se borró");

  // 4h) Scripts: importar .lua (el nombre repetido se renombra) y exportar.
  execSync("mkdir -p /tmp/termx-e2e-scripts && printf -- '-- Script importado en la E2E\\ntermx.log(\"hola\")\\n' > /tmp/termx-e2e-scripts/hola.lua");
  await click(await css('[data-testid="session-tools"] [data-dock="scripts"]'));
  await waitFind(() => css('[data-testid="script-import"]'));
  await exec(`return window.__termxScriptsImport(["/tmp/termx-e2e-scripts/hola.lua"])`);
  await exec(`return window.__termxScriptsImport(["/tmp/termx-e2e-scripts/hola.lua"])`);
  await waitFind(() => css('[data-script="hola-2.lua"]'));
  await waitFind(() => xp(`//*[@data-script="hola.lua"]//*[contains(., "Script importado en la E2E")]`));
  await exec(`return window.__TAURI_INTERNALS__.invoke("script_export", { name: "hola.lua", dest: "/tmp/termx-e2e-scripts/exportado.lua" })`);
  await waitTrue(() => existsSync("/tmp/termx-e2e-scripts/exportado.lua"), "no se exportó el script");
  await click(await css('[data-testid="dock-close"]'));

  // 5) Ajustes: idioma (solo aquí), apariencia y terminal.
  await click(await css('[data-testid="settings-open"]'));
  await click(await waitFind(() => css('[data-section="appearance"]')));
  await click(await waitFind(() => css('[data-testid="set-showHost"]')));
  await shot("ui-04-ajustes-apariencia");
  // Tema Blanco y negro: neutros puros y terminal en grises.
  await click(await css('[data-theme-id="mono"]'));
  await waitTrue(async () => (await exec(`return document.documentElement.dataset.theme`)) === "mono", "no se aplicó el tema mono");
  await click(await css('[data-testid="settings-done"]'));
  await sleep(400);
  await shot("ui-04b-tema-mono");
  await click(await css('[data-testid="settings-open"]'));
  await click(await waitFind(() => css('[data-section="appearance"]')));
  await click(await waitFind(() => css('[data-theme-id="violet"]')));
  await click(await css('[data-section="general"]'));
  await setInput(await waitFind(() => css('[data-testid="settings-language"]')), "en");
  await waitFind(() => xp(`//h2[normalize-space(.)="Settings"]`));
  await shot("ui-05-settings-en");
  await setInput(await css('[data-testid="settings-language"]'), "es");
  await click(await css('[data-testid="settings-done"]'));
  await waitTrue(async () => !(await exists('[data-testid="settings"]')), "Ajustes no se cerró");
  expect(await exists('[role=treeitem] .font-mono'), "no se ve la IP bajo la sesión");

  // 6) Buscador de sesiones.
  await click(await css('[data-testid="finder-open"]'));
  await type(await waitFind(() => css('[data-testid="finder-input"]')), "lab");
  await waitFind(() => xp(`//*[@data-testid="finder"]//*[@role="option"][contains(., "LAB-RT01")]`));
  await shot("ui-06-buscador");
  await type(await css('[data-testid="finder-input"]'), "\uE00C");
  await waitTrue(async () => !(await exists('[data-testid="finder"]')), "el buscador no se cerró");

  // 7) Transferencias: SFTP sin terminal; una sola pestaña sin conectar.
  await click(await css('[data-tool="transfers"]'));
  await click(await css('[data-tool="transfers"]'));
  expect(await exec(`return document.querySelectorAll('[data-testid=tab][data-kind=xfer]').length`) === 1, "solo una transferencia sin conectar");
  await setInput(await waitFind(() => css('[data-testid="xfer-host"]')), "127.0.0.1");
  await setInput(await css('[data-testid="xfer-user"]'), "admin");
  await setInput(await css('[data-testid="xfer-pass"]'), "lab");
  await setInput(await css('input[type=number][max="65535"]'), String(PORT));
  await click(await css('[data-testid="xfer-connect"]'));
  await waitFind(() => css('[data-testid="xfer-remote"] [data-entry="running-config.txt"]'), 15000);
  await click(await waitFind(() => css('[data-testid="xfer-local"] [data-entry="termx-e2e-subir.txt"]')));
  await click(await css('[data-testid="xfer-upload"]'));
  await waitTrue(() => existsSync(`${SFTP_ROOT}/termx-e2e-subir.txt`), "no se subió el archivo", 15000);
  await waitFind(() => css('[data-testid="xfer-queue"] [data-state="done"]'));
  await sleep(300);
  await shot("ui-07-transferencias");

  // 8) Conexión perdida con la pestaña abierta: círculo rojo en el árbol y en la pestaña.
  await click(await waitFind(() => css('[data-testid="tab"][data-kind="term"] button')));
  fake.kill("SIGKILL");
  await waitTrue(async () => (await attr('[role=treeitem][data-kind=session] [data-status]', "data-status")) === "down", "el círculo no se puso rojo", 20000);
  await sleep(300);
  await shot("ui-08-caida");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message, e.stack);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  fake.kill();
  await wd("DELETE", s("")).catch(() => {});
}
