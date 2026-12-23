// E2E de importar sesiones de otros clientes. Ver e2e/README.md.
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import { connect } from "node:net";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";

const ROOT = resolve(fileURLToPath(import.meta.url), "../../../..");
const SHOTS = process.env.SHOTS ?? "/tmp/termx-e2e/import";
mkdirSync(SHOTS, { recursive: true });

const D = "http://127.0.0.1:4444";
const APP = process.env.APP ?? `${ROOT}/target/debug/termx-desktop`;
const FAKE = `${ROOT}/target/debug/termx-fake-device`;
const HOME = "/tmp/termx-e2e-import-home";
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
async function trustHostKey() {
  await waitFind(() => xp(`//h2[contains(., "Host desconocido")]`), 15000);
  await click(await button("Confiar y guardar"));
}
const exists = (q) => exec(`return !!document.querySelector(arguments[0])`, [q]);
async function waitTrue(fn, msg, ms = 10000) {
  const t0 = Date.now();
  while (Date.now() - t0 < ms) { if (await fn()) return; await sleep(150); }
  throw new Error(msg);
}


// Archivos de cada cliente.
rmSync(HOME, { recursive: true, force: true });
mkdirSync(`${HOME}/.ssh`, { recursive: true });
execFileSync("puttygen", ["-q", "-t", "ed25519", "-o", `${HOME}/.ssh/red.ppk`, "--new-passphrase", "/dev/null"]);
execFileSync("puttygen", [`${HOME}/.ssh/red.ppk`, "-O", "public-openssh", "-o", `${HOME}/.ssh/red.pub`]);
writeFileSync(`${HOME}/.ssh/config`, `Host puerta
  HostName 127.0.0.1
  Port 2270

Host core-rtr-01
  HostName 127.0.0.1
  Port 2271
  ProxyJump puerta
  LocalForward 18080 127.0.0.1:80

Host web-nube
  HostName 198.51.100.7
  ProxyCommand nc -X 4 -x proxy:1080 %h %p

Host sw-proxy
  HostName sw.invalid
  Port 2275
  ProxyCommand nc -X connect -x 127.0.0.1:3199 %h %p

Host con-agente
  HostName 198.51.100.8
  IdentityFile ~/.ssh/red.pub
  IdentityAgent ~/.1password/agent.sock

Host *
  User netops
  IdentityFile ~/.ssh/red.ppk
`);
const reg = `Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Sitio%20M%C3%A9xico]
"HostName"="10.1.0.1"
"PortNumber"=dword:00000016
"Protocol"="ssh"
"UserName"="admin"
"ProxyMethod"=dword:00000006
"ProxyHost"="203.0.113.9"
"ProxyPort"=dword:00000016
"ProxyUsername"="salto"

[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\consola%20rack%204]
"Protocol"="serial"
"SerialLine"="COM4"
"SerialSpeed"=dword:00002580

[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\cruda]
"HostName"="10.1.0.3"
"Protocol"="raw"
`;
writeFileSync(`${HOME}/putty.reg`, Buffer.from(`\ufeff${reg}`, "utf16le"));
const term = "#MobaFont%10%0%0%-1%15#0# #-1";
writeFileSync(`${HOME}/sesiones.mxtsessions`, Buffer.from(["[Bookmarks]", "SubRep=", "ImgNum=42", "", "[Bookmarks_1]",
  "SubRep=Clientes\\Acme México", "ImgNum=41",
  `pe-01=#109#0%10.3.0.1%22%netops%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1${term}`,
  `sw-viejo=#98#1%10.3.0.2%23%${term}`, `escritorio=#91#4%10.3.0.4%3389%admin${term}`, ""].join("\r\n"), "latin1"));
mkdirSync(`${HOME}/Config/Sessions/Backbone/Core`, { recursive: true });
writeFileSync(`${HOME}/Config/Sessions/Backbone/Core/p-01.ini`,
  'S:"Protocol Name"=SSH2\r\nS:"Hostname"=10.4.0.1\r\nD:"[SSH2] Port"=000008ae\r\nS:"Username"=netops\r\nS:"Password V2"=02:secreto\r\nZ:"Description"=00000001\r\n Rack 4\r\n');
// XML de "Export Settings": pe-lab salta por «interno», que a su vez salta por «puerta».
const crt = (name, port, firewall) => `<key name="${name}">
        <dword name="Is Session">1</dword>
        <string name="Protocol Name">SSH2</string>
        <string name="Hostname">127.0.0.1</string>
        <string name="Username">crt</string>
        <dword name="[SSH2] Port">${port}</dword>
        <string name="Firewall Name">${firewall}</string>
        <dword name="Use Global Public Key">0</dword>
        <string name="Identity Filename V2">${HOME}/.ssh/red.ppk</string>
      </key>`;
writeFileSync(`${HOME}/securecrt-bastiones.xml`, `<?xml version="1.0" encoding="UTF-8"?>
<VanDyke version="3.0">
  <key name="Sessions">
    <key name="Backbone">
      ${crt("pe-lab", 2274, "Session:Saltos\\interno")}
    </key>
    <key name="Saltos">
      ${crt("interno", 2273, "Session:Saltos/puerta-crt")}
      ${crt("puerta-crt", 2272, "None")}
    </key>
  </key>
</VanDyke>
`);
writeFileSync(`${HOME}/otro.dat`, "nada que ver\n");

const fakes = [["linux", 2270], ["cisco", 2271], ["linux", 2272], ["linux", 2273], ["juniper", 2274], ["huawei", 2275]].map(([p, port]) => spawn(FAKE, ["--persona", p, "--port", String(port)], { stdio: "ignore" }));
// Proxy HTTP: el nombre `sw.invalid` no existe, así que solo se llega si TermX lo usa.
const asked = [];
const proxy = createServer().on("connect", (req, client) => {
  asked.push(req.url);
  const up = connect(Number(req.url.split(":")[1]), "127.0.0.1", () => {
    client.write("HTTP/1.1 200 OK\r\n\r\n");
    up.pipe(client).pipe(up);
  });
  up.on("error", () => client.destroy());
  client.on("error", () => up.destroy());
}).listen(3199, "127.0.0.1");
const rows = (st) => exec(`return [...document.querySelectorAll('[data-testid="import-preview"] tr[data-status' + (arguments[0] ? '="' + arguments[0] + '"' : '') + ']')].map((r) => r.innerText)`, [st ?? ""]);
const load = async (path) => {
  await exec(`return window.__termxImportFile(arguments[0])`, [path]);
  await sleep(250);
};
const treeHas = (text) => waitFind(() => xp(`//*[@role="treeitem"][contains(., "${text}")]`));
const openImport = async () => {
  await click(await waitFind(() => css('[data-testid="tree-import"]')));
  await waitFind(() => css('[data-testid="import-dialog"]'));
};
const runImport = async () => {
  await click(await css('[data-testid="import-run"]'));
  await waitTrue(async () => !(await exists('[data-testid="import-dialog"]')), "el diálogo no se cerró");
};

const sess = await wd("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": { application: APP } } } });
sid = sess.sessionId;
try {
  await wd("POST", s("/window/rect"), { width: 1400, height: 860 }).catch(() => {});
  await waitFind(() => css("#root header"), 20000);
  await exec(`localStorage.clear(); localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(600);

  // 1) OpenSSH, encontrado solo en este equipo.
  await openImport();
  await click(await waitFind(() => css('[data-testid="import-found"] [data-source="sshConfig"]')));
  await waitTrue(async () => (await rows("ready")).length === 5, "deben salir 5 sesiones de ~/.ssh/config");
  expect((await rows()).some((r) => r.includes("vía puerta")), "falta el bastión de core-rtr-01");
  expect((await rows()).some((r) => r.includes("proxy sin importar")), "falta el aviso del proxy SOCKS4");
  expect((await rows()).some((r) => r.includes("sw-proxy") && r.includes("por proxy HTTP 127.0.0.1:3199") && !r.includes("sin importar")), "falta el proxy de sw-proxy");
  expect((await rows()).some((r) => r.includes("con-agente") && r.includes("con agente SSH")), "falta el agente");
  // El bastión se importa aunque se desmarque, porque core-rtr-01 lo usa.
  await click(await css('[data-testid="import-preview"] input[aria-label="puerta"]'));
  expect(await exec(`const i = document.querySelector('input[aria-label="puerta"]'); return i.checked && i.disabled`), "el bastión debe seguir marcado");
  await shot("01-openssh");
  await runImport();
  await treeHas("core-rtr-01");

  // 2) Conectar de verdad: bastión y equipo con la llave .ppk importada.
  const node = await treeHas("core-rtr-01");
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`, [{ [EL]: node }]);
  await trustHostKey();
  await sleep(500);
  await trustHostKey();
  await waitScreen("LAB-RT01", 15000);
  await sleep(400);
  await shot("02-conectada-por-bastion");

  // 2b) Y por el proxy importado.
  const viaProxy = await treeHas("sw-proxy");
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`, [{ [EL]: viaProxy }]);
  await trustHostKey();
  await waitScreen("LAB-HW01", 15000);
  expect(asked.includes("sw.invalid:2275"), `el proxy no recibió la petición: ${asked}`);
  await sleep(400);
  await shot("08-conectada-por-proxy");

  // 3) PuTTY (.reg en UTF-16).
  await openImport();
  await load(`${HOME}/putty.reg`);
  expect((await rows()).some((r) => r.includes("Sitio México") && r.includes("vía 203.0.113.9")), "PuTTY: falta el salto");
  expect((await rows()).some((r) => r.includes("COM4:9600")), "PuTTY: falta la consola serie");
  expect(await exec(`return document.querySelector('[data-testid="import-dialog"]').innerText.includes("1 raw")`), "PuTTY: falta la omitida");
  await shot("03-putty");
  await runImport();
  await treeHas("Sitio México");
  await treeHas("Bastiones");

  // 4) MobaXterm (Windows-1252, carpetas anidadas).
  await openImport();
  await load(`${HOME}/sesiones.mxtsessions`);
  expect((await rows()).some((r) => r.includes("Clientes / Acme México")), "MobaXterm: falta la carpeta");
  await shot("04-mobaxterm");
  await runImport();
  await treeHas("Acme México");

  // 5) SecureCRT (carpeta Config) y un archivo ajeno, en inglés.
  await exec(`localStorage.setItem("termx.lang", "en"); location.reload();`);
  await sleep(800);
  await openImport();
  await load(`${HOME}/otro.dat`);
  await waitFind(() => xp(`//*[@role="alert"][contains(., "recognize this file")]`));
  await load(`${HOME}/Config`);
  expect((await rows()).some((r) => r.includes("Backbone / Core") && r.includes("10.4.0.1:2222")), "SecureCRT: fila incorrecta");
  await shot("05-securecrt-en");
  await runImport();
  await treeHas("Backbone");

  // 6) SecureCRT con dos bastiones encadenados: se conecta de verdad a través de los dos.
  await exec(`localStorage.setItem("termx.lang", "es"); location.reload();`);
  await sleep(800);
  await openImport();
  await load(`${HOME}/securecrt-bastiones.xml`);
  const crtRows = await rows("ready");
  expect(crtRows.length === 3, "SecureCRT: deben salir 3 sesiones");
  expect(crtRows.some((r) => r.includes("pe-lab") && r.includes("vía interno")), "SecureCRT: pe-lab debe saltar por interno");
  expect(crtRows.some((r) => r.includes("interno") && r.includes("vía puerta-crt")), "SecureCRT: interno debe saltar por puerta-crt");
  await shot("06-securecrt-bastiones");
  await runImport();
  const pe = await treeHas("pe-lab");
  await exec(`arguments[0].dispatchEvent(new MouseEvent("dblclick", { bubbles: true }))`, [{ [EL]: pe }]);
  for (let k = 0; k < 3; k++) { await trustHostKey(); await sleep(500); } // una llave por salto y la del equipo
  await waitScreen("LAB-MX01", 15000);
  await sleep(400);
  await shot("07-securecrt-conectada");

  // 7) Repetir el mismo archivo no duplica nada.
  await openImport();
  await load(`${HOME}/putty.reg`);
  expect((await rows("exists")).length === 3 && (await rows("ready")).length === 0, "la segunda vez todo debe existir");
  expect(await exec(`return document.querySelector('[data-testid="import-run"]').disabled`), "no hay nada que importar");
  console.log("OK");
} catch (e) {
  console.error("FALLO:", e.message, e.stack);
  await shot("zz-fallo").catch(() => {});
  process.exitCode = 1;
} finally {
  fakes.forEach((f) => f.kill());
  proxy.close();
  proxy.closeAllConnections();
  await wd("DELETE", s("")).catch(() => {});
}
