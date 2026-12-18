// E2E de la Fase 2 contra la app real (tauri-driver + WebKitWebDriver). Ver e2e/README.md.
import net from "node:net";
import { existsSync } from "node:fs";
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

/** Lee el banner SSH a través de un túnel local (directo o SOCKS5). */
function banner(port, socksTo) {
  return new Promise((ok, fail) => {
    const c = net.connect(port, "127.0.0.1");
    let buf = Buffer.alloc(0);
    let stage = socksTo ? "greet" : "data";
    c.setTimeout(5000, () => { c.destroy(); fail(new Error("timeout")); });
    c.on("error", fail);
    c.on("connect", () => { if (socksTo) c.write(Buffer.from([5, 1, 0])); });
    c.on("data", (d) => {
      buf = Buffer.concat([buf, d]);
      if (stage === "greet" && buf.length >= 2) {
        buf = buf.subarray(2);
        stage = "reply";
        const p = Buffer.alloc(2); p.writeUInt16BE(socksTo);
        c.write(Buffer.concat([Buffer.from([5, 1, 0, 1, 127, 0, 0, 1]), p]));
      }
      if (stage === "reply" && buf.length >= 10) {
        if (buf[1] !== 0) { c.destroy(); fail(new Error(`SOCKS rep ${buf[1]}`)); return; }
        buf = buf.subarray(10);
        stage = "data";
      }
      if (stage === "data" && buf.includes(10)) { c.destroy(); ok(buf.toString().trim()); }
    });
  });
}

/** Acepta todas las llaves de host que se pregunten (una por salto). */
async function acceptHostKeys(n) {
  for (let i = 0; i < n; i++) {
    await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
    if (i === 0) { await sleep(300); await shot("04-llave-bastion"); }
    await click(await button("Confiar y guardar"));
    await sleep(400);
  }
}

const SFTP_ROOT = process.env.SFTP_ROOT ?? "/tmp/termx-e2e-sftp";
const UPLOAD = process.env.UPLOAD ?? "/tmp/termx-e2e-upload/running-config.txt";

const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } };
const sess = await wd("POST", "/session", caps);
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1360, height: 820 }).catch(() => {});
  await waitFind(() => css("#root nav"), 20000);
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(500);
  await waitFind(() => xp(`//h1[contains(., "Conexión rápida")]`), 20000);

  // 0) Formulario rápido: protocolos y puerto serie.
  await click(await waitFind(() => xp(`//button[@role="radio"][normalize-space(.)="Serie"]`)));
  await sleep(400);
  await shot("01-rapida-serie");
  await click(await waitFind(() => xp(`//button[@role="radio"][normalize-space(.)="SSH"]`)));

  // 1) Bóveda con una credencial.
  await click(await button("Bóveda bloqueada"));
  await click(await button("Desbloquear o crear"));
  await type(await waitFind(() => css('input[placeholder="contraseña maestra"]')), "maestra-e2e-123");
  await type(await css('input[placeholder="repite la contraseña maestra"]'), "maestra-e2e-123");
  await click(await button("Crear"));
  await waitFind(() => xp(`//h3[contains(., "Añadir credencial")]`), 20000);
  await setInput(await labeled("Etiqueta"), "NOC");
  await setInput(await labeled("Usuario (opcional)"), "noc");
  await setInput(await labeled("Contraseña"), "lab");
  await click(await button("Guardar en la bóveda"));
  await waitFind(() => xp(`//td[normalize-space(.)="NOC"]`));
  await click(await css('button[aria-label="Cerrar"]'));

  // 2) Carpeta con la credencial; dentro un bastión y un equipo que salta por él con un túnel.
  await click(await button("+ carpeta"));
  await setInput(await labeled("Nombre"), "Core");
  await setInput(await labeled("Autenticación", "select"), "vault");
  const credSel = await labeled("Credencial", "select");
  await setInput(credSel, await exec(`return arguments[0].options[1].value`, [{ [EL]: credSel }]));
  await click(await button("Guardar"));
  const newIn = async () => {
    const folder = await waitFind(() => xp(`//span[normalize-space(.)="Core"]/..`));
    await exec(`arguments[0].dispatchEvent(new MouseEvent("contextmenu", {bubbles: true, clientX: 80, clientY: 120}))`, [{ [EL]: folder }]);
    await click(await button("Nueva sesión aquí"));
    await waitFind(() => xp(`//h2[normalize-space(.)="Nueva sesión"]`));
    await sleep(300);
  };
  await newIn();
  await setInput(await labeled("Nombre"), "bastion-01");
  await setInput(await labeled("Host o IP"), "127.0.0.1");
  await setInput(await labeled("Puerto"), "2230");
  await click(await button("Guardar"));
  await waitFind(() => xp(`//span[normalize-space(.)="bastion-01"]`));

  await newIn();
  await setInput(await labeled("Nombre"), "hw-core-01");
  await setInput(await labeled("Host o IP"), "127.0.0.1");
  await setInput(await labeled("Puerto"), "2231");
  const jumpSel = await waitFind(() => xp(`//div[@role="dialog"]//label[span[normalize-space(.)="Saltar por (bastión)"]]//select`));
  await setInput(jumpSel, await exec(`return [...arguments[0].options].find(o => o.text.startsWith("bastion-01")).value`, [{ [EL]: jumpSel }]));
  await setInput(await waitFind(() => css('select[aria-label="Túneles al conectar"]')), "own");
  await setInput(await waitFind(() => css('input[aria-label="Puerto"][placeholder="Puerto"]')), "15022");
  await setInput(await css('input[aria-label="Destino"]'), "127.0.0.1");
  await setInput(await css('input[aria-label="Puerto destino"]'), "2231");
  await sleep(300);
  await shot("02-editor-bastion-tunel");
  await click(await button("Guardar"));
  const target = await waitFind(() => xp(`//span[normalize-space(.)="hw-core-01"]/..`));

  // 3) Conectar: dos llaves de host (bastión y destino), túnel del perfil abierto.
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", {bubbles: true}))`, [{ [EL]: target }]);
  await acceptHostKeys(2);
  await waitScreen("<LAB-HW01>", 15000);
  const status = await waitFind(async () => {
    const t = await exec(`return document.querySelector('[data-testid="status"]').innerText`);
    if (!t.includes("vía 1 bastión") || !t.includes("1 túnel")) throw new Error(t);
    return t;
  });
  console.log("estado:", status);
  console.log("túnel L 15022 →", await banner(15022));
  await sleep(500);
  await shot("03-sesion-via-bastion");

  // 4) Panel de túneles: añadir un SOCKS5 y usarlo.
  await click(await waitFind(() => xp(`//footer//button[normalize-space(.)="Túneles"]`)));
  await waitFind(() => xp(`//li//span[contains(., "L 127.0.0.1:15022")]`));
  await setInput(await waitFind(() => css('[role="dialog"] select[aria-label="Tipo"]')), "dynamic");
  await setInput(await css('[role="dialog"] input[aria-label="Puerto"]'), "11080");
  await click(await button("Abrir túnel"));
  await waitFind(() => xp(`//li//span[contains(., "D 127.0.0.1:11080")]`));
  console.log("SOCKS5 11080 →", await banner(11080, 2231));
  await sleep(1300);
  await shot("05-tuneles");
  await click(await css('[role="dialog"] button[aria-label="Cerrar"]'));

  // 5) SFTP sobre la misma conexión (que pasa por el bastión).
  await click(await waitFind(() => xp(`//footer//button[normalize-space(.)="SFTP"]`)));
  await waitFind(() => xp(`//tr[@data-entry="config.cfg"]`), 15000);
  // Nueva carpeta.
  await click(await css('button[aria-label="Nueva carpeta"]'));
  await type(await waitFind(() => css('[role="dialog"] input')), "backups");
  await click(await button("Aceptar"));
  await waitFind(() => xp(`//tr[@data-entry="backups"]`));
  // Subida = mismo camino que soltar archivos del sistema sobre el panel.
  await exec(`window.__termxSftpDrop([arguments[0]])`, [UPLOAD]);
  await waitFind(() => xp(`//tr[@data-entry="running-config.txt"]`), 15000);
  // Arrastrar una fila sobre una carpeta = moverla.
  await exec(`const dt = new DataTransfer();
    const row = document.querySelector('tr[data-entry="running-config.txt"]');
    const dir = document.querySelector('tr[data-entry="backups"]');
    row.dispatchEvent(new DragEvent("dragstart", {bubbles: true, dataTransfer: dt}));
    dir.dispatchEvent(new DragEvent("dragover", {bubbles: true, cancelable: true, dataTransfer: dt}));
    dir.dispatchEvent(new DragEvent("drop", {bubbles: true, cancelable: true, dataTransfer: dt}));`);
  await waitFind(() => xp(`//p[contains(., "Movido a /backups")]`));
  if (!existsSync(`${SFTP_ROOT}/backups/running-config.txt`)) throw new Error("no se movió en el servidor");
  // Descargar.
  await click(await waitFind(() => xp(`//tr[@data-entry="config.cfg"]/td[1]`)));
  await click(await css('button[aria-label="Descargar"]'));
  // Carpeta de descargas del sistema (sin XDG configurado, la carpeta personal).
  const saved = await waitFind(async () => {
    const p = await exec(`return [...document.querySelectorAll('[data-testid="sftp-transfers"] [data-state="done"] div[title]')].map(e => e.title).find(t => t.endsWith("config.cfg"))`);
    if (!p) throw new Error("descarga sin terminar");
    return p;
  }, 15000);
  if (!existsSync(saved)) throw new Error(`no se descargó config.cfg en ${saved}`);
  console.log("descargado en", saved);
  await sleep(300);
  await shot("06-sftp");

  // 6) Snippet solo para Huawei: escribe system-view en el panel activo.
  await click(await button("+ snippet"));
  await setInput(await labeled("Nombre"), "Modo sistema");
  await setInput(await labeled("Comandos (uno por línea)", "textarea"), "system-view\ndisplay this");
  await click(await waitFind(() => xp(`//label[normalize-space(.)="Huawei"]/input`)));
  await sleep(200);
  await shot("07-snippet-editor");
  await click(await button("Guardar"));
  await click(await waitFind(() => xp(`//div[@data-testid="snippet-bar"]//button[normalize-space(.)="Modo sistema"]`)));
  await waitScreen("[LAB-HW01]");
  await sleep(500);
  await shot("08-snippet-enviado");

  // 7) Telnet con login automático: el snippet de Huawei desaparece en MikroTik.
  await click(await css('nav button[aria-label="Nueva sesión"]'));
  await click(await waitFind(() => xp(`//button[@role="radio"][normalize-space(.)="Telnet"]`)));
  await setInput(await css('input[placeholder="host o IP"]'), "127.0.0.1");
  await setInput(await css('input[aria-label="Puerto"]'), "2323");
  await setInput(await css('input[placeholder^="usuario"]'), "admin");
  await setInput(await css('input[type="password"]'), "lab");
  await click(await button("Conectar"));
  await waitScreen("[admin@LAB-MT01] >", 15000);
  await waitFind(async () => {
    const n = await exec(`return document.querySelectorAll('[data-testid="snippet-bar"] button[title*="system-view"]').length`);
    if (n !== 0) throw new Error("snippet de Huawei visible en MikroTik");
    return true;
  });
  await sleep(500);
  await shot("09-telnet-mikrotik");

  // 8) En inglés.
  await setInput(await css('footer select'), "en");
  await click(await waitFind(() => xp(`//nav/div[1]/button[1]`)));
  await waitFind(() => xp(`//span[normalize-space(.)="Sessions"]`));
  await sleep(600);
  await shot("10-ingles-sftp");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  await wd("DELETE", s("")).catch(() => {});
}
