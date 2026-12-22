import { test } from "node:test";
import assert from "node:assert/strict";
import {
  ghostOf, historySuggestions, looksLikePrompt, merge, nextWord, parseOsc7, parseShellPrompt, parseTitle, pathSuggestions, pathToken,
  resolveDir, sameHost, shellEscape, wasRejected,
} from "../src/features/completion/engine.ts";
import { CompletionController } from "../src/features/completion/controller.ts";

test("reconoce los prompts de cada fabricante", () => {
  for (const p of [
    "R1>", "R1#", "R1(config-if)#", "<HW01>", "[HW01]", "[*HW01-GigabitEthernet0/0/1]", "netops@MX01> ", "A:PE01# ", "*A:PE01>config# ",
    "[admin@MT01] > ", "FGT01 # ", "FGT01 (global) # ", "ops@srv01:~$ ", "[root@srv01 ~]# ", "alex@mac ~ % ", "❯ ", "PS C:\\Users\\ops> ", "ftp-core>",
  ]) assert.ok(looksLikePrompt(p), p);
  for (const p of [
    "", "Password: ", "Password>", "[sudo] password for ops: ", "Proceed with reload? [confirm]", "[Y/N]", "[yes/no]", "> ", "mysql> ",
    "MariaDB [(none)]> ", ">>> ", "lab=# ", "10.0.0.1:6379> ", "Descargando 45%", "Username: ", " --More-- ",
  ]) assert.ok(!looksLikePrompt(p), p);
});

test("carpeta actual a partir del prompt, el título y OSC 7", () => {
  assert.deepEqual(parseShellPrompt("ops@srv01:~/docs$ "), { user: "ops", host: "srv01", cwd: "~/docs" });
  assert.deepEqual(parseShellPrompt("(venv) ops@srv01:/var/log$ "), { user: "ops", host: "srv01", cwd: "/var/log" });
  assert.deepEqual(parseShellPrompt("[root@srv01 ~]# "), { user: "root", host: "srv01", cwd: "~" });
  // RHEL solo enseña el último tramo: no se adivina.
  assert.deepEqual(parseShellPrompt("[root@srv01 log]# "), { user: "root", host: "srv01", cwd: undefined });
  assert.deepEqual(parseShellPrompt("probe-01:/etc# "), { host: "probe-01", cwd: "/etc" });
  for (const p of ["R1#", "netops@MX01# ", "A:PE01# ", "FGT01 # ", "[admin@MT01] > "]) assert.equal(parseShellPrompt(p), null, p);
  assert.deepEqual(parseTitle("ops@srv01: /var/log"), { user: "ops", host: "srv01", cwd: "/var/log" });
  assert.equal(parseTitle("vim notas.txt"), null);
  assert.deepEqual(parseOsc7("file://srv01/home/ops/mis%20docs"), { host: "srv01", cwd: "/home/ops/mis docs" });
  assert.ok(sameHost("srv01.lab.local", "SRV01"));
});

test("dónde va una ruta", () => {
  const tok = (l) => { const t = pathToken(l); return t && [t.dir, t.name, t.dirsOnly]; };
  assert.deepEqual(tok("cat /etc/ho"), ["/etc/", "ho", false]);
  assert.deepEqual(tok("cat no"), ["", "no", false]);
  assert.deepEqual(tok("cd "), ["", "", true]);
  assert.deepEqual(tok("sudo tail -f log/sys"), ["log/", "sys", false]);
  assert.deepEqual(tok("ps aux | grep x > /tmp/o"), ["/tmp/", "o", false]);
  assert.deepEqual(tok("nginx -c --conf=/etc/ng"), ["/etc/", "ng", false]);
  assert.deepEqual(tok("cat mis\\ do"), ["", "mis do", false]);
  assert.deepEqual(tok("./des"), ["./", "des", false]);
  for (const l of ["systemctl restart ng", "cat ", "cat -n", "cat \"mis do", "cat $HOME/x", "cat /etc/*.co", "curl http://x/y", "scp a ops@h:/etc/x", "ls ~ot", "cat"]) {
    assert.equal(tok(l), null, l);
  }
  assert.equal(resolveDir("docs/", "~", "/home/ops"), "/home/ops/docs/");
  assert.equal(resolveDir("", "~/x", "/home/ops"), "/home/ops/x");
  assert.equal(resolveDir("~/x/", undefined, "/home/ops"), "/home/ops/x/");
  assert.equal(resolveDir("/etc/", undefined, undefined), "/etc/");
  assert.equal(resolveDir("", undefined, "/home/ops"), null);
  assert.equal(resolveDir("", "~", undefined), null);
  assert.equal(resolveDir("", "~", "/"), "/");
});

const f = (name, kind = "file") => ({ name, kind, size: 0, modified: null, permissions: null });

test("los nombres peligrosos no se ofrecen y los raros se escapan", () => {
  const names = (l, entries) => pathSuggestions(pathToken(l), entries).map((s) => s.insert);
  assert.deepEqual(names("cat no", [f("notas.txt"), f("no\rreboot"), f("no\u202egpj"), f("nodo", "dir")]), ["tas.txt", "do/"]);
  assert.deepEqual(names("cat mi", [f("mi; rm -rf $HOME.txt")]), ["\\;\\ rm\\ -rf\\ \\$HOME.txt"]);
  assert.deepEqual(names("cd ", [f("a", "dir"), f("b"), f("enlace", "link"), f(".oculta", "dir")]), ["a/", "enlace"]);
  assert.deepEqual(names("ls .", [f(".bashrc"), f("x")]), ["bashrc"]);
  assert.equal(shellEscape("año_1-2.txt"), "año_1-2.txt");
});

const h = (cmd, host, extra = {}) => ({ cmd, host, label: `n-${host}`, vendor: "cisco", config: false, count: 1, last: 1, destructive: false, ...extra });

test("primero este equipo, luego los del mismo fabricante y modo", () => {
  const entries = [
    h("show version", "b"), h("show clock", "a"), h("show interfaces", "a"), h("show arp", "c", { vendor: "huawei" }),
    h("show version", "a"), h("shutdown", "a", { config: true }), h("show logging", "b"),
  ];
  const scope = { host: "a", vendor: "cisco", config: false };
  const got = historySuggestions("sh", entries, [{ cmd: "show x", destructive: false }], scope);
  assert.deepEqual(got.map((s) => [s.kind, s.text, s.insert]), [
    ["host", "show version", "ow version"], ["host", "show interfaces", "ow interfaces"], ["host", "show clock", "ow clock"], ["host", "show x", "ow x"],
    ["vendor", "show logging", "ow logging"],
  ]);
  assert.equal(got[4].from, "n-b");
  assert.equal(historySuggestions("show clock", entries, [], scope).length, 0);
  assert.equal(historySuggestions("sh", entries, [], { host: "z", vendor: "unknown", config: false }).length, 0);
  const all = merge(got, [{ kind: "file", text: "f", insert: "f", destructive: false }]);
  assert.deepEqual(all.map((s) => s.kind), ["host", "host", "host", "host", "file", "vendor"]);
});

test("un comando destructivo no sale como texto gris", () => {
  const got = historySuggestions("re", [h("reload", "a", { destructive: true })], [], { host: "a", vendor: "cisco", config: false });
  assert.equal(got.length, 1);
  assert.equal(ghostOf(got), undefined);
});

test("por palabras y errores del equipo", () => {
  assert.equal(nextWord("ow ip int"), "ow");
  assert.equal(nextWord(" ip int"), " ip");
  assert.equal(nextWord("log/syslog"), "log/");
  assert.ok(wasRejected("     ^\n% Invalid input detected at '^' marker."));
  assert.ok(wasRejected("foo: command not found"));
  assert.ok(!wasRejected("Interface  IP-Address"));
});

// ---------- Controlador con una terminal de mentira ----------

const invoked = [];
globalThis.window = Object.assign(globalThis, {
  __TAURI_INTERNALS__: {
    invoke: async (cmd, args) => {
      invoked.push([cmd, args]);
      if (cmd === "history_list") return [];
      if (cmd === "history_add") return { ...args.entry, count: 1, last: 1, destructive: false };
      return null;
    },
  },
});
const store = new Map();
globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v), removeItem: (k) => store.delete(k) };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Terminal mínima: `out` escribe lo que manda el equipo. */
function fakeTerm() {
  const rows = [""];
  let x = 0;
  const on = { parsed: [], title: [] };
  const line = (y) => (rows[y] === undefined ? undefined : {
    isWrapped: false,
    translateToString: (trim, a = 0, b = 80) => { const s = rows[y].padEnd(80).slice(a, b); return trim ? s.trimEnd() : s; },
  });
  const buffer = { type: "normal", viewportY: 0, baseY: 0, getLine: line, get cursorX() { return x; }, get cursorY() { return rows.length - 1; } };
  const sub = (l) => (cb) => { l.push(cb); return { dispose() {} }; };
  const term = {
    buffer: { active: buffer, normal: buffer },
    parser: { registerOscHandler: () => ({ dispose() {} }) },
    onWriteParsed: sub(on.parsed), onTitleChange: sub(on.title), onScroll: sub([]), onResize: sub([]),
    registerMarker: (o) => ({ line: rows.length - 1 + o, isDisposed: false, dispose() {} }),
    focus() {},
    sent: "",
    input(d) { term.sent += d; term.type(d); },
    out(s) {
      for (const c of s) {
        if (c === "\n") { rows.push(""); x = 0; }
        else { rows[rows.length - 1] = rows[rows.length - 1].slice(0, x) + c; x++; }
      }
      on.parsed.forEach((f) => f());
    },
  };
  return term;
}

function setup(info, over = {}) {
  const term = fakeTerm();
  const calls = [];
  let view = null;
  const c = new CompletionController(term, {
    enabled: () => true, remote: () => true, session: () => ({ id: 1, protocol: "ssh", host: "10.0.0.1", vendor: "cisco", hostname: "R1", config: false, ...info }),
    home: async () => { calls.push("home"); return "/home/ops"; },
    list: async (_s, d) => { calls.push(`list ${d}`); return [f("notas.txt"), f("nodo", "dir")]; },
    shellHistory: async () => { calls.push("history"); return [{ cmd: "cat /etc/hosts", destructive: false }]; },
    render: (v) => { view = v; },
    ...over,
  });
  term.type = (d) => { c.onInput(d); term.out(d); };
  c.connected();
  return { term, c, calls, view: () => view, key: (key, mods = {}) => c.onKey({ key, ...mods }) };
}

test("Cisco: aprende del uso, sugiere y nunca abre otro canal", async () => {
  const s = setup({});
  s.term.out("R1#");
  s.term.type("show version");
  s.c.onInput("\r");
  s.term.out("\nCisco IOS\nR1#");
  s.term.type("shwo");
  s.c.onInput("\r");
  s.term.out("\n% Invalid input detected\nR1#");
  s.term.type("sh");
  await sleep(20);
  s.term.type("o");
  assert.deepEqual(s.view().items.map((i) => i.text), ["show version"]);
  assert.equal(s.view().ghost, "w version");
  // Enter y Tab sin elegir nada son del equipo; ↑ también.
  for (const k of ["Enter", "Tab", "ArrowUp"]) assert.equal(s.key(k), false, k);
  assert.equal(s.key("ArrowRight"), true);
  assert.equal(s.term.sent, "w version");
  assert.deepEqual(s.calls, []);
  s.c.dispose();
});

test("una contraseña sin eco o en su pregunta no se guarda", async () => {
  const s = setup({});
  invoked.length = 0;
  s.term.out("R1>");
  s.term.type("enable");
  s.c.onInput("\r");
  s.term.out("\nPassword: ");
  for (const ch of "cisco123") s.c.onInput(ch);
  s.c.onInput("\r");
  s.term.out("\nR1#");
  // Pregunta sin eco que sí parece un prompt.
  for (const ch of "otra456") s.c.onInput(ch);
  s.c.onInput("\r");
  s.term.out("\nR1#");
  s.c.dispose();
  await sleep(5);
  assert.deepEqual(invoked.filter(([c]) => c === "history_add").map(([, a]) => a.entry.cmd), ["enable"]);
});

test("con teclas sin eco, → no se intercepta", async () => {
  const s = setup({ host: "10.0.0.7" });
  s.term.out("R1#");
  s.term.type("show clock");
  s.c.onInput("\r");
  s.term.out("\n12:00\nR1#");
  s.term.type("sh");
  await sleep(5);
  s.term.type("o");
  assert.ok(s.view());
  s.c.onInput("w"); // enviada, el eco aún no llega
  assert.equal(s.key("ArrowRight"), false);
  s.c.dispose();
});

test("Linux: rutas e historial por SFTP; dentro de otro equipo, no", async () => {
  let hostname = "srv01";
  const s = setup({ get hostname() { return hostname; }, vendor: "linux", host: "10.0.0.9" });
  s.term.out("ops@srv01:~$ ");
  s.term.type("cat no");
  await sleep(20);
  assert.deepEqual(s.calls, ["home", "list /home/ops", "history"]);
  assert.deepEqual(s.view().items.map((i) => i.text), ["notas.txt", "nodo/"]);
  assert.equal(s.key("ArrowDown"), true);
  assert.equal(s.key("ArrowDown"), true);
  assert.equal(s.key("Enter"), true);
  assert.equal(s.term.sent, "do/");
  s.c.onInput("\r");
  s.term.out("\nops@otro:~$ ");
  hostname = "otro";
  s.calls.length = 0;
  s.term.type("cat no");
  await sleep(20);
  assert.deepEqual(s.calls, []);
  assert.equal(s.view(), null);
  s.c.dispose();
});

test("si el servidor corta al abrir el canal, no se reintenta", async () => {
  const s = setup({ vendor: "linux", host: "10.0.0.66", hostname: "srv01" }, { home: () => new Promise(() => {}) });
  s.term.out("ops@srv01:~$ ");
  s.term.type("ls");
  s.c.closed(true);
  assert.deepEqual(JSON.parse(store.get("termx.completion.nosftp")), ["10.0.0.66"]);
  s.c.dispose();
  const again = setup({ vendor: "linux", host: "10.0.0.66", hostname: "srv01" });
  again.term.out("ops@srv01:~$ ");
  again.term.type("ls /e");
  await sleep(10);
  assert.deepEqual(again.calls, []);
  again.c.dispose();
});
