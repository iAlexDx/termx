// E2E de la Fase 3 contra la app real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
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

  // 1) Cisco: distintivo, modo y resaltado de `show ip interface brief`.
  await quick(2240);
  await waitPane(0, "LAB-RT01>", 15000);
  await badge("cisco", "user");
  await typeTerminal("enable\r");
  await badge("cisco", "privileged");
  await typeTerminal("show ip interface brief\r");
  await waitPane(0, "Loopback0");
  await sleep(300);
  const ip = await colorOf("192.168.10.1");
  const down = await colorOf("administratively down");
  const intf = await colorOf("GigabitEthernet0/0 ");
  console.log("colores: ip", ip, "· down", down, "· interfaz", intf);
  expect(ip === "p14", `IPv4 en cian claro (p14), llegó ${ip}`);
  expect(down === "p1", `down en rojo (p1), llegó ${down}`);
  expect(intf === "p12", `interfaz en azul claro (p12), llegó ${intf}`);
  await typeTerminal("show logging\r");
  await waitPane(0, "ADJCHANGE");
  await typeTerminal("foo\r");
  await waitPane(0, "% Invalid input");
  await sleep(400);
  expect((await colorOf("% Invalid input")) === "p9b", "error en rojo claro y negrita");
  await shot("01-resaltado-cisco");

  // 2) Pantalla alternativa: sin resaltado (como en vim/top/less).
  await typeTerminal("pager\r");
  await waitPane(0, "PAGER Gi0/1 down");
  await sleep(200);
  const inPager = await colorOf("down 10.0.0.1");
  expect(inPager === "default", `en la pantalla alternativa no se pinta, llegó ${inPager}`);
  await typeTerminal("q\r");
  await waitPane(0, "LAB-RT01#");

  // 3) Huawei en vista de sistema: la pestaña se marca en rojo (modo configuración).
  await quick(2241);
  await waitPane(1, "<LAB-HW01>", 15000);
  await typeTerminal("display interface brief\r");
  await waitPane(1, "LoopBack0");
  await typeTerminal("system-view\r");
  await badge("huawei", "config");
  const accent = await exec(`return [...document.querySelectorAll('nav [data-testid="tab"]')][1].style.borderBottomColor`);
  console.log("acento de la pestaña Huawei:", accent);
  expect(accent.includes("239, 68, 68"), `acento rojo en modo config, llegó ${accent}`);

  // 4) Juniper.
  await quick(2242, "netops");
  await waitPane(2, "netops@LAB-MX01>", 15000);
  await badge("juniper", "user");
  await sleep(300);
  await shot("02-pestanas-fabricante-modo");

  // 5) Multi-Exec: sintaxis de Huawei hacia los tres → avisos y confirmación en rojo.
  await click(await waitFind(() => xp(`//footer//button[normalize-space(.)="Multi-Exec"]`)));
  await click(await button("Todas"));
  await setInput(await waitFind(() => css('[data-testid="mx-command"]')), "display interface brief");
  const warnings = await waitFind(async () => {
    const t = await exec(`return document.querySelector('[data-testid="mx-warnings"]')?.innerText ?? ""`);
    if (!t.includes("Sintaxis de otro fabricante")) throw new Error(t);
    return t;
  });
  console.log("avisos:\n" + warnings);
  expect(warnings.includes("En modo configuración: LAB-HW01"), "aviso de modo config");
  expect(warnings.includes("Sintaxis de otro fabricante para: LAB-RT01, LAB-MX01"), "aviso de sintaxis ajena");
  expect(warnings.includes("Fabricantes mezclados: Cisco, Huawei, Juniper"), "aviso de fabricantes mezclados");
  await sleep(200);
  await shot("03-multiexec-avisos");
  await click(await button("Enviar"));
  await waitFind(() => xp(`//h2[contains(., "¿Enviar a 3 sesión(es)?")]`));
  await sleep(200);
  await shot("04-multiexec-confirmar");
  await click(await button("Enviar igualmente"));
  await waitPane(1, "[LAB-HW01]display interface brief\nInterface"); // Huawei lo entiende
  await waitPane(0, "% Invalid input detected"); // Cisco no
  const sent = await exec(`return document.querySelector('[data-testid="status"]').innerText`);
  expect(sent.includes("Enviado a 3 de 3"), sent);

  // 6) Solo Cisco + Juniper con `show`: aviso leve (fabricantes mezclados), sin confirmación.
  await click(await waitFind(() => css(`[data-testid="mx-target-LAB-HW01"] input`)));
  await setInput(await css('[data-testid="mx-command"]'), "show interfaces terse");
  await sleep(400);
  await click(await button("Enviar"));
  await waitPane(2, "ge-0/0/0.0");
  const dialogs = await exec(`return document.querySelectorAll('[role="dialog"]').length`);
  expect(dialogs === 0, "sin confirmación para un comando de lectura sin sintaxis ajena");

  // 7) Teclado espejo: lo escrito en un panel llega a los destinos.
  await click(await css('[data-testid="mx-mirror"]'));
  await typeTerminal("echo espejo-e2e\r");
  await waitPane(0, "espejo-e2e");
  await waitPane(2, "espejo-e2e");
  expect(!(await screenOf(1)).includes("espejo-e2e"), "el Huawei no era destino");
  await sleep(300);
  await shot("05-teclado-espejo");
  await click(await css('[data-testid="mx-mirror"]'));

  // 8) Fabricante a mano: el switch Cisco-like resulta ser un HPE Aruba.
  const ciscoTab = await css('nav [data-testid="tab"]');
  await exec(`arguments[0].dispatchEvent(new MouseEvent("contextmenu", {bubbles: true, clientX: 120, clientY: 40}))`, [{ [EL]: ciscoTab }]);
  await click(await waitFind(() => xp(`//div[@role="menu"]//button[contains(., "HPE Aruba")]`)));
  await badge("hp_aruba");
  await sleep(300);
  await shot("06-fabricante-manual");

  // 9) Regla propia de resaltado: se aplica al momento en las sesiones abiertas.
  await click(await waitFind(() => xp(`//footer//button[normalize-space(.)="Resaltado"]`)));
  await click(await button("+ regla"));
  await setInput(await labeled("Nombre"), "Equipos del laboratorio");
  await setInput(await css('[data-testid="hl-pattern"]'), "(");
  await waitFind(() => xp(`//p[contains(., "Expresión regular no válida")]`));
  await setInput(await css('[data-testid="hl-pattern"]'), "LAB-[A-Z0-9]+");
  await waitFind(() => xp(`//p[contains(., "Patrón válido")]`));
  await setInput(await labeled("Color", "select"), "brightMagenta");
  await click(await waitFind(() => xp(`//label[contains(., "Negrita")]/input`)));
  await click(await button("Guardar"));
  await waitFind(() => xp(`//span[normalize-space(.)="Equipos del laboratorio"]`));
  await sleep(200);
  await shot("07-panel-resaltado");
  await click(await css('[role="dialog"] button[aria-label="Cerrar"]'));
  await sleep(300);
  await exec(`document.querySelector('nav [data-testid="tab"] button').click()`);
  await typeTerminal("\r");
  await sleep(600);
  const custom = await colorOf("LAB-RT01#");
  expect(custom === "p13b", `regla propia en magenta claro y negrita, llegó ${custom}`);

  // 10) En inglés, con los avisos de Multi-Exec traducidos.
  await setInput(await css('footer select'), "en");
  await click(await button("All"));
  await setInput(await css('[data-testid="mx-command"]'), "reload");
  await waitFind(async () => {
    const t = await exec(`return document.querySelector('[data-testid="mx-warnings"]')?.innerText ?? ""`);
    if (!t.includes("Destructive command")) throw new Error(t);
    return t;
  });
  await sleep(300);
  await shot("08-ingles-multiexec");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
