// Pruebas del intérprete de la línea de comando: `pnpm test` (node --test, sin dependencias).
import { test } from "node:test";
import assert from "node:assert/strict";
import { LineTracker, parseCommand, toCommand, commandTitle } from "../src/features/newtab/commandLine.ts";

const saved = [
  { id: "p1", name: "core-sw1", host: "10.10.0.1", protocol: "ssh" },
  { id: "p2", name: "bastion-dc1", host: "172.16.0.5", protocol: "ssh" },
  { id: "p3", name: "mikrotik-ap", host: "192.168.88.1", protocol: "telnet" },
];
const ok = (src, caps) => {
  const r = parseCommand(src, saved, caps);
  assert.ok(r && r.ok, `${src}: ${JSON.stringify(r)}`);
  return r;
};
const err = (src, caps) => {
  const r = parseCommand(src, saved, caps);
  assert.ok(r && !r.ok, `${src} debía fallar: ${JSON.stringify(r)}`);
  return r.error.key;
};

test("ssh con usuario, host y puerto", () => {
  const { command } = ok("ssh user@1.1.1.1 -p 2222");
  assert.deepEqual(
    { p: command.protocol, u: command.user, h: command.host, port: command.port },
    { p: "ssh", u: "user", h: "1.1.1.1", port: 2222 },
  );
  assert.equal(ok("ssh -p2200 a@h.lab").command.port, 2200);
  assert.equal(ok("ssh a@h.lab:2201").command.port, 2201);
  assert.equal(ok("ssh -l admin 10.0.0.1").command.user, "admin");
});

test("usuario y host al revés se corrige con aviso", () => {
  const r = ok("ssh 1.1.1.1@user");
  assert.equal(r.command.user, "user");
  assert.equal(r.command.host, "1.1.1.1");
  assert.equal(r.notes[0].key, "swapped");
  assert.equal(r.notes[0].level, "warn");
});

test("sin protocolo asume SSH; sin usuario avisa", () => {
  const r = ok("admin@10.0.0.9");
  assert.equal(r.command.protocol, "ssh");
  assert.ok(r.notes.some((n) => n.key === "assumedSsh"));
  assert.ok(ok("ssh 10.0.0.9").notes.some((n) => n.key === "noUser"));
});

test("URLs ssh:// y telnet://", () => {
  const s = ok("ssh://root@10.1.1.1:2022").command;
  assert.deepEqual([s.user, s.host, s.port], ["root", "10.1.1.1", 2022]);
  const t = ok("telnet://10.0.0.1").command;
  assert.deepEqual([t.protocol, t.port], ["telnet", 23]);
});

test("telnet con puerto posicional", () => {
  const t = ok("telnet 10.0.0.1 2323").command;
  assert.deepEqual([t.protocol, t.host, t.port], ["telnet", "10.0.0.1", 2323]);
});

test("llave, bastión guardado, legacy y log", () => {
  const c = ok('ssh admin@10.0.0.9 -i "~/.ssh/mi llave" -J bastion-dc1 --legacy --log').command;
  assert.equal(c.keyPath, "~/.ssh/mi llave");
  assert.equal(c.jumpId, "p2");
  assert.ok(c.legacy && c.log);
  assert.ok(ok("ssh a@b.c -o KexAlgorithms=+diffie-hellman-group1-sha1").command.legacy);
  assert.equal(err("ssh a@b.c -J otro@1.2.3.4"), "jumpNotSaved");
});

test("serie: puerto, velocidad y formato", () => {
  const c = ok("serial COM3 9600").command;
  assert.equal(c.protocol, "serial");
  assert.deepEqual(c.serial, { port: "COM3", baudRate: 9600, dataBits: 8, parity: "none", stopBits: 1, flowControl: "none" });
  const d = ok("serial /dev/ttyUSB0 115200 7E1 --rtscts").command.serial;
  assert.deepEqual([d.baudRate, d.dataBits, d.parity, d.flowControl], [115200, 7, "even", "hardware"]);
  assert.ok(ok("com4").notes.some((n) => n.key === "defaultBaud"));
  assert.ok(ok("serial COM3 12345").notes.some((n) => n.key === "oddBaud"));
  assert.equal(err("serial 9600"), "missingSerialPort");
});

test("sesiones guardadas: nombre, open, /S y ssh nombre", () => {
  for (const src of ["core-sw1", "open core-sw1", "/S core-sw1", "ssh core-sw1", "OPEN Core-SW1"]) {
    const c = ok(src).command;
    assert.deepEqual([c.kind, c.id], ["profile", "p1"], src);
  }
  // Con opciones se conecta al host de la sesión, sin heredar.
  const c = ok("ssh otro@core-sw1 -p 2222").command;
  assert.deepEqual([c.kind, c.host, c.user], ["quick", "10.10.0.1", "otro"]);
  assert.equal(err("open no-existe"), "unknownSession");
});

test("errores claros", () => {
  assert.equal(err("ping 1.1.1.1"), "unknownCommand");
  assert.equal(err("ssh 300.1.1.1"), "badIp");
  assert.equal(err("ssh a@1.1.1.1 -p 70000"), "badPort");
  assert.equal(err("ssh"), "missingHost");
  assert.equal(err("ssh -p"), "missingValue");
  assert.equal(err("telnet 1.1.1.1", { telnet: false, serial: true }), "notInEdition");
  assert.equal(parseCommand("   ", saved), null);
});

test("ida y vuelta: toCommand produce algo que se vuelve a entender igual", () => {
  for (const src of ["ssh user@1.1.1.1 -p 2222", "telnet -l admin 10.0.0.1 2323", "serial COM3 9600", "ssh a@h.lab -i ~/.ssh/id -J bastion-dc1 --legacy --log"]) {
    const c = ok(src).command;
    assert.deepEqual(ok(toCommand(c)).command, c, src);
  }
  assert.equal(commandTitle(ok("ssh user@1.1.1.1 -p 2222").command), "user@1.1.1.1:2222");
});

test("LineTracker: Enter devuelve la línea tecleada; flechas o Tab la invalidan", () => {
  const t = new LineTracker();
  for (const ch of "sshx") t.feed(ch);
  t.feed("\x7f");
  t.feed(" a@b");
  assert.deepEqual(t.feed("\r"), { line: "ssh a@b" });
  t.feed("ss");
  t.feed("\t");
  assert.deepEqual(t.feed("\r"), { line: null });
  t.feed("ls");
  t.feed("\x03");
  assert.equal(t.current(), "");
});
