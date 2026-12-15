import assert from "node:assert/strict";
import { test } from "node:test";
import { moveRoute } from "../src/features/mcp-gateway/route-order.ts";

test("reorders routes by stable id, including routes on later pages", () => {
  const routes = Array.from({ length: 130 }, (_, i) => ({ id: `route-${i}` }));
  const moved = moveRoute(routes, "route-110", "route-101");
  assert.ok(moved);
  assert.equal(moved.length, routes.length);
  assert.equal(moved[101].id, "route-110");
  assert.equal(moved[102].id, "route-101");
  assert.equal(routes[101].id, "route-101");
  assert.equal(new Set(moved.map((item) => item.id)).size, routes.length);
});

test("ignores unchanged or nonexistent route ids", () => {
  const routes = [{ id: "one" }, { id: "two" }];
  assert.equal(moveRoute(routes, "one", "one"), null);
  assert.equal(moveRoute(routes, "one", "missing"), null);
  assert.equal(moveRoute(routes, "missing", "one"), null);
});
