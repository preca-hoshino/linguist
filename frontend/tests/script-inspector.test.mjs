import assert from "node:assert/strict";
import { test } from "node:test";
import {
  getConfigPath,
  parseConfigPath,
  scriptHasInspectorSource,
  setConfigPath,
} from "../src/features/script-inspector/path-utils.ts";
import { en } from "../src/i18n/locales/en.ts";
import { zhCN } from "../src/i18n/locales/zh-CN.ts";
import { zhTW } from "../src/i18n/locales/zh-TW.ts";
import { ja } from "../src/i18n/locales/ja.ts";

test("config path parser handles dotted and indexed paths and blocks prototype pollution", () => {
  assert.deepEqual(parseConfigPath("tiers[0].inputPrice"), [
    { kind: "key", key: "tiers" },
    { kind: "index", index: 0 },
    { kind: "key", key: "inputPrice" },
  ]);
  assert.deepEqual(parseConfigPath("__proto__.polluted"), []);
  assert.deepEqual(parseConfigPath("a.constructor.b"), []);
});

test("getConfigPath and setConfigPath immutably read and update nested arrays/objects", () => {
  const initial = { tiers: [{ inputPrice: "1.0" }] };
  const updated = setConfigPath(initial, "tiers[0].inputPrice", "2.5");
  assert.equal(getConfigPath(initial, "tiers[0].inputPrice"), "1.0");
  assert.equal(getConfigPath(updated, "tiers[0].inputPrice"), "2.5");

  const extended = setConfigPath(updated, "nested.flag", true);
  assert.equal(getConfigPath(extended, "nested.flag"), true);
});

test("scriptHasInspectorSource detects exported onInspector functions and precomputed flags", () => {
  assert.equal(scriptHasInspectorSource("export function onInspector(ui) {}", false), true);
  assert.equal(scriptHasInspectorSource("export async function onIngress(ctx) {}", false), false);
  assert.equal(scriptHasInspectorSource("export const tags = [];", true), true);
});

test("all 4 locale bundles maintain scriptInspector key parity after preview removal", () => {
  const enKeys = Object.keys(en.scriptInspector).sort();
  assert.deepEqual(Object.keys(zhCN.scriptInspector).sort(), enKeys);
  assert.deepEqual(Object.keys(zhTW.scriptInspector).sort(), enKeys);
  assert.deepEqual(Object.keys(ja.scriptInspector).sort(), enKeys);
  assert.ok(enKeys.includes("tplOnInspector"));
  assert.ok(!enKeys.some((key) => key.startsWith("preview") || key === "configSnapshot" || key === "noInspectorInScript"));
});
