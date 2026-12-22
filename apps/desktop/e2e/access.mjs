// E2E de los métodos de acceso: doble factor, proxy con contraseña y agente SSH.
// Ver e2e/README.md. El agente (`ssh-agent`) tiene que ser el que ve la app: SSH_AUTH_SOCK.
import { writeFileSync } from "node:fs";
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
function expect(cond, msg) {
  if (!cond) throw new Error(msg);
}

const ENTER = "\uE007";
async function answerPassword(pw = "lab") {
  const input = await waitFind(() => xp(`//div[@role="dialog"][.//h2[contains(., "Contraseña") or contains(., "Password")]]//input[@type="password"]`), 15000);
  await type(input, pw + ENTER);
}
async function trustHostKey() {
  await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
  await click(await button("Confiar y guardar"));
}


const PORT_2FA = 2270;
const PORT_ANY = 2271;
const PORT_PROXY = 2272;
const sims = [
  spawn(FAKE, ["--persona", "cisco", "--port", String(PORT_2FA), "--two-factor-password", "buena", "--proxy-port", String(PORT_PROXY)], { stdio: "ignore" }),
  spawn(FAKE, ["--persona", "huawei", "--port", String(PORT_ANY)], { stdio: "ignore" }),
];
execSync("rm -f /tmp/termx-e2e-key* && ssh-keygen -q -t ed25519 -N '' -C alex@laptop -f /tmp/termx-e2e-key && ssh-add -q /tmp/termx-e2e-key");

/** Comando de Tauri desde la página (para preparar datos sin repetir pantallas ya probadas). */
const invoke = (cmd, args = {}) => wd("POST", s("/execute/async"), {
  script: `const done = arguments[arguments.length - 1];
    window.__TAURI_INTERNALS__.invoke(arguments[0], arguments[1]).then((v) => done({ ok: v ?? null }), (e) => done({ err: e }));`,
  args: [cmd, args],
}).then((r) => { if (r.err) throw new Error(`${cmd}: ${JSON.stringify(r.err)}`); return r.ok; });
const openByName = (name) => waitFind(async () => {
  const el = await xp(`//*[@role="treeitem"][contains(., "${name}")]`);
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`, [{ [EL]: el }]);
});
const newSession = async (name, port) => {
  await click(await css('[data-testid="tree-new-session"]'));
  await setInput(await labeled("Nombre"), name);
  await setInput(await labeled("Host o IP"), "127.0.0.1");
  await setInput(await labeled("Puerto"), String(port));
  await setInput(await labeled("Usuario"), "netops");
};
const code = async (value) => {
  const el = await waitFind(() => css('[data-testid="auth-prompt"] input'), 15000);
  await type(el, value + ENTER);
};

const sess = await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } });
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1400, height: 860 }).catch(() => {});
  await waitFind(() => css("#root header"), 20000);
  await exec(`localStorage.clear(); localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(600);
  await waitFind(() => css('[data-testid="tree-new-session"]'), 20000);
  await invoke("vault_create", { master: "maestra-e2e" });
  const add = (label, username, password) =>
    invoke("vault_add", { credential: { label, username, secret: { kind: "password", password } } });
  const core = await add("Core", "netops", "buena");
  const proxy = await add("Proxy corporativo", "proxy", "secreta");

  // 1) Sesión con contraseña de la bóveda, por un proxy SOCKS5 con usuario, y doble factor.
  await newSession("CORE-2FA", PORT_2FA);
  await setInput(await labeled("Autenticación", "select"), "vault");
  await setInput(await labeled("Credencial", "select"), core.id);
  await setInput(await css('[data-testid="proxy-fields"] select'), "socks5");
  await setInput(await labeled("Host del proxy"), "127.0.0.1");
  await setInput(await waitFind(() => css('[data-testid="proxy-fields"] input[type="number"]')), String(PORT_PROXY));
  await setInput(await labeled("Usuario y contraseña", "select"), proxy.id);
  await exec(`document.querySelector('[data-testid="proxy-fields"]').scrollIntoView({ block: "center" })`);
  await shot("access-01-proxy");
  await click(await button("Guardar"));
  await openByName("CORE-2FA");
  await trustHostKey();
  await waitFind(() => css('[data-testid="auth-prompt"] input'), 15000);
  await shot("access-02-codigo");
  // Cancelar cierra el intento y no vuelve a preguntar la contraseña.
  await click(await button("Cancelar"));
  await waitScreen("Autenticación cancelada");
  await sleep(500); // el aviso entra con una animación
  await click(await button("Reconectar (Enter)"));
  await code("123456");
  await waitScreen("LAB-RT01");
  console.log("doble factor por proxy: ok");

  // 2) Agente SSH: el editor enseña sus llaves y la sesión entra sin contraseña.
  await newSession("BORDE-AGENTE", PORT_ANY);
  await setInput(await labeled("Autenticación", "select"), "agent");
  await waitFind(() => xp(`//*[@data-testid="agent-fields"]//option[contains(., "alex@laptop")]`));
  await exec(`document.querySelector('[data-testid="agent-fields"]').scrollIntoView({ block: "center" })`);
  await shot("access-03-agente");
  await click(await button("Guardar"));
  await openByName("BORDE-AGENTE");
  await trustHostKey();
  await waitScreen("LAB-HW01");
  console.log("agente: ok");

  // 3) Conexión rápida con el agente.
  await click(await css('[data-tool="connect"]'));
  await type(await waitFind(() => css('[data-testid="cmd-input"]')), `ssh netops@127.0.0.1 -p ${PORT_ANY}`);
  await setInput(await css('[data-testid="quick-auth"]'), "agent");
  await shot("access-04-rapida");
  const count = async () => (await screenText()).split("LAB-HW01").length;
  const before = await count();
  await waitFind(() => xp(`//*[contains(., "Entendí esto")]//span[contains(., "Agente SSH")]`));
  await type(await css('[data-testid="cmd-input"]'), ENTER);
  for (let i = 0; i < 60 && (await count()) <= before; i++) await sleep(150);
  expect((await count()) > before, "la conexión rápida con el agente no entró");
  console.log("conexión rápida con agente: ok");

  // 4) Aviso de llave física, PIN y textos en inglés (sin hardware: se simula el evento).
  await exec(`localStorage.setItem("termx.lang", "en"); location.reload();`);
  await waitFind(() => css('[data-testid="tree-new-session"]'), 20000);
  await sleep(500);
  await invoke("plugin:event|emit", { event: "security-key-touch", payload: { host: "core-01", waiting: true } });
  await invoke("plugin:event|emit", { event: "auth-prompt", payload: {
    promptId: 999, kind: "pin", user: "netops", host: "core-01", port: 22, title: "", instructions: "",
    fields: [{ prompt: "", echo: false }], retry: true,
  } });
  await waitFind(() => xp(`//h2[contains(., "Security key PIN")]`));
  await waitFind(() => xp(`//*[@data-testid="touch-key"][contains(., "Touch your security key")]`));
  await shot("access-05-ingles");
  console.log("TODO OK");
} catch (e) {
  await shot("access-error").catch(() => {});
  throw e;
} finally {
  await wd("DELETE", s("")).catch(() => {});
  for (const p of sims) p.kill();
}
