import assert from "node:assert/strict";
import { test } from "node:test";
import { drainNdjsonLines, parseBatchLine } from "../src/lib/batch.ts";

test("drains complete NDJSON lines and keeps the trailing fragment", () => {
  const first = drainNdjsonLines('{"id":"a","status":200,"body":{}}\n{"id":"b"');
  assert.deepEqual(first.lines, ['{"id":"a","status":200,"body":{}}']);
  assert.equal(first.rest, '{"id":"b"');

  const second = drainNdjsonLines(`${first.rest},"status":200,"body":[]}\n`);
  assert.deepEqual(second.lines, ['{"id":"b","status":200,"body":[]}']);
  assert.equal(second.rest, "");
});

test("parses batch result items and the done sentinel", () => {
  const item = parseBatchLine('{"id":"overview","status":200,"body":{"ok":true}}');
  assert.deepEqual(item, {
    kind: "item",
    item: { id: "overview", status: 200, body: { ok: true } },
  });
  assert.deepEqual(parseBatchLine('{"done":true}'), { kind: "done" });
});

test("rejects malformed or incomplete lines", () => {
  assert.deepEqual(parseBatchLine("not json"), { kind: "invalid" });
  assert.deepEqual(parseBatchLine('{"id":"missing-status"}'), { kind: "invalid" });
  assert.deepEqual(parseBatchLine("[]"), { kind: "invalid" });
});
