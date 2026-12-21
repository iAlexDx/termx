import { test } from "node:test";
import assert from "node:assert/strict";
import { parseBatch, rowSettings, folderPath } from "../src/features/import/batch.ts";

const VENDORS = [{ vendor: "cisco", os: "cisco_ios" }, { vendor: "mikrotik", os: "router_os" }];
const HEAD = ["Nombre", "Host o IP *", "Protocolo *", "Puerto", "Usuario", "Autenticación", "Credencial de la bóveda", "Fabricante", "Carpeta", "Etiquetas", "Notas"];

test("la plantilla de ejemplo se lee con estados", () => {
  const rows = [
    ["Instrucciones arriba"],
    HEAD,
    ["core-rtr-03", "10.10.0.3", "SSH", "22", "admin", "Bóveda", "Acme / admin", "Detectar automáticamente", "Acme Telecom / Core", "core", ""],
    ["", "10.30.1.2", "Telnet", "23", "admin", "Contraseña", "", "MikroTik RouterOS", "Acme Telecom / Sitios", "", ""],
    ["consola-COM4", "COM4", "Serie", "9600", "", "", "", "Cisco IOS", "Laboratorio", "consola", ""],
    ["dup", "10.30.1.2", "Telnet", "23", "", "", "", "", "", "", ""],
    ["", "", "SSH", "", "", "", "", "", "", "", ""],
    ["x", "1.1.1.1", "rdp", "", "", "", "", "", "", "", ""],
    ["y", "10.0.0.9", "SSH", "", "", "", "", "", "", "", ""],
  ];
  const { rows: out } = parseBatch(rows, {
    existing: [{ id: "e1", host: "10.0.0.9" }],
    credentials: [{ id: "c1", label: "Acme / admin" }],
    vendors: VENDORS,
  });
  assert.equal(out[0].status, "ready");
  assert.equal(out[0].credentialId, "c1");
  assert.deepEqual(out[0].folder, ["Acme Telecom", "Core"]);
  assert.equal(out[0].line, 3);
  assert.equal(out[1].vendor.vendor, "mikrotik");
  assert.equal(out[1].protocol, "telnet");
  assert.equal(out[2].protocol, "serial");
  assert.equal(rowSettings(out[2]).serial.baudRate, 9600);
  assert.equal(out[3].error, "import.err.repeated");
  assert.equal(out[4].error, "import.err.noHost");
  assert.equal(out[5].error, "import.err.protocol");
  assert.equal(out[6].status, "exists");
  assert.equal(out[6].existingId, "e1");
});

test("bóveda cerrada o credencial desconocida es un error", () => {
  const rows = [HEAD, ["a", "1.1.1.1", "SSH", "", "", "Bóveda", "nadie", "", "", "", ""]];
  assert.equal(parseBatch(rows, { existing: [], credentials: null, vendors: VENDORS }).rows[0].error, "import.err.vaultLocked");
  assert.equal(parseBatch(rows, { existing: [], credentials: [], vendors: VENDORS }).rows[0].error, "import.err.credential");
});

test("CSV en inglés y sin cabecera reconocible", () => {
  const ok = parseBatch([["Name", "Host", "Protocol", "Port"], ["r", "2.2.2.2", "ssh", "2222"]], { existing: [], credentials: [], vendors: VENDORS });
  assert.equal(ok.rows[0].port, 2222);
  assert.equal(parseBatch([["a", "b"]], { existing: [], credentials: [], vendors: VENDORS }).error, "import.err.noHeader");
  assert.deepEqual(folderPath(" A / B /"), ["A", "B"]);
});
