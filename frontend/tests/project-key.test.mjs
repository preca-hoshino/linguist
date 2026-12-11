import assert from "node:assert/strict";
import { test } from "node:test";
import { generateProjectKey } from "../src/features/catalog/project-key.ts";

test("project keys use 32 secure random bytes encoded as unpadded Base64URL", (t) => {
  const random = t.mock.method(globalThis.crypto, "getRandomValues", (bytes) => {
    assert.ok(bytes instanceof Uint8Array);
    assert.equal(bytes.length, 32);
    return bytes.fill(251);
  });

  assert.equal(generateProjectKey(), "lin-model--_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_s");
  assert.equal(random.mock.callCount(), 1);
});

test("independently generated keys match the project token format", () => {
  const keys = Array.from({ length: 20 }, generateProjectKey);
  for (const key of keys) {
    assert.match(key, /^lin-model-[A-Za-z0-9_-]{43}$/);
    assert.equal(Buffer.from(key.slice("lin-model-".length), "base64url").length, 32);
  }
  assert.equal(new Set(keys).size, keys.length);
});

test("random source failures propagate instead of using a weaker fallback", (t) => {
  t.mock.method(globalThis.crypto, "getRandomValues", () => {
    throw new Error("random source unavailable");
  });
  assert.throws(generateProjectKey, /random source unavailable/);
});
