import assert from "node:assert/strict";
import { test } from "node:test";
import { normalizeFxComparison } from "../src/features/monitoring/fx-comparison.ts";

test("normalizes multiple currency pairs against the common interval start", () => {
  const result = normalizeFxComparison("2026-01-01", [
    { key: "CNY", points: [{ date: "2026-01-01", rate: "7" }, { date: "2026-01-02", rate: "7.7" }, { date: "2026-01-03", rate: null }] },
    { key: "EUR", points: [{ date: "2026-01-01", rate: "1" }, { date: "2026-01-02", rate: null }, { date: "2026-01-03", rate: "0.9" }] },
  ]);
  assert.deepEqual(result.unavailable, []);
  assert.deepEqual(result.points[0], { label: "2026-01-01", values: { CNY: 100, EUR: 100 } });
  assert.ok(Math.abs(result.points[1].values.CNY - 110) < 1e-9);
  assert.equal(result.points[1].values.EUR, undefined);
  assert.equal(result.points[2].values.CNY, undefined);
  assert.equal(result.points[2].values.EUR, 90);
});

test("does not substitute a later date or invalid baseline for a missing start", () => {
  const result = normalizeFxComparison("2026-01-01", [
    { key: "JPY", points: [{ date: "2026-01-01", rate: null }, { date: "2026-01-02", rate: "100" }] },
    { key: "GBP", points: [{ date: "2026-01-01", rate: "0" }] },
    { key: "USD", points: [{ date: "2026-01-02", rate: "1" }] },
  ]);
  assert.deepEqual(result.unavailable, ["JPY", "GBP", "USD"]);
  assert.deepEqual(result.points, []);
});
