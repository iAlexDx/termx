import { test } from "node:test";
import assert from "node:assert/strict";
import { pasteLines, pasteNeedsConfirm } from "../src/features/settings/uiSettings.ts";

test("pegar una línea (con o sin Enter final) no pide confirmación", () => {
  assert.equal(pasteNeedsConfirm("show version"), false);
  assert.equal(pasteNeedsConfirm("show version\n"), false);
  assert.equal(pasteLines("show version\r\n"), 1);
});

test("varias líneas o mucho texto piden confirmación", () => {
  assert.equal(pasteNeedsConfirm("conf t\ninterface Gi0/1\n"), true);
  assert.equal(pasteLines("a\r\nb\rc"), 3);
  assert.equal(pasteNeedsConfirm("x".repeat(201)), true);
  assert.equal(pasteNeedsConfirm("x".repeat(200)), false);
  assert.equal(pasteNeedsConfirm("a\nb\nc", 4), false);
  assert.equal(pasteNeedsConfirm("a\nb\nc\nd", 4), true);
});
