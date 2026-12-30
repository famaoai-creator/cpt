import test from "node:test";
import assert from "node:assert/strict";
import { amount, explore, money, step } from "../assets/explore.js";

// No seed to keep: the same rows each time, a few dear ones among many cheap.
const rows = Array.from({ length: 120 }, (_, i) => ({ key: `r${i}`, cells: {
  cost: i % 17 === 0 ? null : i % 11 === 0 ? 3 + (i % 7) * 1.7 : 0.1 + (i % 9) * 0.13,
  day: `2026-12-${String(1 + (i * 5) % 30).padStart(2, "0")}`, role: ["writer", "reviewer", null][i % 3], model: i % 4 ? "m1" : "m2" } }));
const view = { rows, columns: [], explore: { measure: "cost", unit: "USD", days: { key: "day", since: "2026-12-01", until: "2026-12-30" }, groups: ["role", "model"] } };
const near = (a, b) => assert.ok(Math.abs(a - b) < 1e-9, `${a} ${b}`);

test("each part says what pressing it leaves", () => {
  const all = explore(view);
  assert.equal(all.rows.length, 120);
  assert.equal(all.days.length, 30);
  const check = (p, state) => { const d = explore(view, state); assert.equal(d.rows.length, p.rows); near(d.sum, p.sum); };
  for (const p of all.days) check(p, { day: p.key });
  for (const p of all.sizes) check(p, { size: p.key, width: all.width });
  for (const group of ["role", "model"]) for (const p of explore(view, { group }).groups) check(p, { group, pick: p.key });
  for (const parts of [all.days, all.groups, all.sizes]) near(parts.reduce((n, p) => n + p.sum, 0), all.total);
});

test("an unknown amount is counted as a row and never as zero", () => {
  const all = explore(view), unknown = rows.filter((r) => r.cells.cost == null).length;
  assert.equal(all.sizes.reduce((n, p) => n + p.rows, 0), 120 - unknown);
  assert.equal(all.days.reduce((n, p) => n + p.rows, 0), 120);
  const odd = { ...view, rows: rows.map((r) => ({ ...r, cells: { ...r.cells, model: r.cells.cost == null ? "odd" : "m" } })) };
  const g = Object.fromEntries(explore(odd, { group: "model" }).groups.map((p) => [p.key, p.known]));
  assert.deepEqual(g, { m: true, odd: false });
  assert.equal(explore(odd, { group: "model", pick: "odd" }).known, false);
});

test("conditions add up, and one that names nothing any more is dropped", () => {
  const all = explore(view), day = all.days.find((p) => p.rows > 2).key;
  const d = explore(view, { day, group: "model", pick: "m1" });
  assert.ok(d.rows.length > 0 && d.rows.every((r) => r.cells.day === day && r.cells.model === "m1"));
  assert.equal(explore(view, { size: 1, width: all.width * 2 }).rows.length, 120);
  assert.equal(explore(view, {}, (list) => list.slice(0, 3)).rows.length, 3);
});

test("the bars are as wide as the amounts ask", () => {
  assert.equal(step([]), 1);
  assert.equal(step([0, 0]), 1);
  assert.equal(step(Array.from({ length: 100 }, (_, i) => i * 0.0646)), 1);
  assert.equal(step([0.002, 0.003, 0.0031]), 0.0005);
  assert.equal(explore({ ...view, rows: [] }).sizes.length, 0);
});

test("amounts read as the text views write them", () => {
  assert.deepEqual([amount(1.5), amount(0.0042), amount(0), money(12.3, "USD"), money(12.3, "EUR")], ["1.50", "0.0042", "0.00", "$12.30", "12.30 EUR"]);
});
