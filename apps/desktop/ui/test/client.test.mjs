import { test } from "node:test";
import assert from "node:assert/strict";
import { clientRows, planImport } from "../src/features/import/client.ts";

const ssh = (name, host, extra = {}) => ({
  name, folder: [], settings: { protocol: "ssh", host, ...extra.settings }, jump: null, notes: "", warnings: [], gateway: false,
  ...Object.fromEntries(Object.entries(extra).filter(([k]) => k !== "settings")),
});
const node = (id, settings) => ({ id, parent: null, name: id, kind: "session", settings, notes: "vieja" });
const opts = (o = {}) => ({
  dup: "skip", off: new Set(), nodes: [], defFolder: "PuTTY", gatewaysFolder: "Bastiones", tagsLabel: "Etiquetas",
  warningsNote: (r) => r.warnings.map((w) => w.code).join(), ...o,
});

test("existe = mismo host, puerto y usuario (si ambos lo tienen)", () => {
  const nodes = [node("a", { host: "10.0.0.1", username: "ana" }), node("b", { host: "10.0.0.2" })];
  const rows = clientRows([
    ssh("1", "10.0.0.1", { settings: { username: "ana" } }),
    ssh("2", "10.0.0.1", { settings: { username: "root" } }),
    ssh("3", "10.0.0.2", { settings: { username: "root", port: 2222 } }),
    ssh("4", "10.0.0.2", { settings: { username: "root" } }),
    ssh("5", ""),
  ], nodes);
  assert.deepEqual(rows.map((r) => r.status), ["exists", "ready", "ready", "exists", "error"]);
});

test("el bastión entra aunque se desmarque, y las posiciones siguen al lote", () => {
  const rows = clientRows([
    ssh("fuera", "1.1.1.1"),
    ssh("destino", "1.1.1.2", { jump: 2, folder: ["Core"], warnings: [{ code: "proxy", detail: "x" }] }),
    ssh("puerta", "1.1.1.3", { gateway: true }),
  ], []);
  const p = planImport(rows, opts({ off: new Set([0, 2]) }));
  assert.deepEqual([...p.included].sort(), [1, 2]);
  assert.ok(p.required.has(2));
  assert.equal(p.items[0].jumpItem, 1);
  assert.deepEqual(p.items.map((i) => i.folder), [["Core"], ["Bastiones"]]);
  assert.equal(p.items[0].notes, "proxy");
  assert.equal(planImport(rows, opts({ off: new Set([0, 1, 2]) })).items.length, 0);
});

test("un bastión ya guardado se usa por su id; actualizar conserva lo que no trae el archivo", () => {
  const nodes = [node("gw", { host: "1.1.1.3" }), node("d", { host: "1.1.1.2", color: "#fff" })];
  const rows = clientRows([ssh("destino", "1.1.1.9", { jump: 1 }), ssh("puerta", "1.1.1.3"), ssh("d2", "1.1.1.2", { settings: { username: "u" } })], nodes);
  const skip = planImport(rows, opts({ nodes }));
  assert.equal(skip.items.length, 1);
  assert.equal(skip.items[0].settings.jump, "gw");
  assert.equal(skip.items[0].jumpItem, undefined);
  const upd = planImport(rows, opts({ nodes, dup: "update" }));
  assert.equal(upd.items[0].jumpItem, 1);
  assert.equal(upd.items[2].updateId, "d");
  assert.equal(upd.items[2].settings.color, "#fff");
  assert.equal(upd.items[2].settings.username, "u");
  assert.equal(upd.items[2].notes, "vieja");
});
