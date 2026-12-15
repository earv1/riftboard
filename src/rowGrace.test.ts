import assert from "node:assert/strict";
import { nextRowMissingDue, ROW_MISSING_GRACE_MS, rowMissingShown, trackRowMissing } from "./rowGrace.ts";

Deno.test("trackRowMissing — a new row-missing card starts its grace; a tracked one keeps its time; a repaired one is dropped", () => {
  const first = trackRowMissing(new Map(), ["a"], 1_000, false);
  assert.deepEqual([...first], [["a", 1_000]]);
  const second = trackRowMissing(first, ["a", "b"], 3_000, false);
  assert.deepEqual([...second], [["a", 1_000], ["b", 3_000]]);
  // "a"'s row arrived; when it goes missing again its grace starts over.
  const third = trackRowMissing(second, ["b"], 4_000, false);
  assert.deepEqual([...third], [["b", 3_000]]);
  assert.deepEqual([...trackRowMissing(third, ["a", "b"], 9_000, false)], [["b", 3_000], ["a", 9_000]]);
});

Deno.test("trackRowMissing — immediate (a board's first paint, no peer connected): new cards show at once, tracked ones keep their time", () => {
  const since = trackRowMissing(new Map([["a", 1_000]]), ["a", "b"], 2_000, true);
  assert.deepEqual([...since], [["a", 1_000], ["b", -Infinity]]);
  assert.equal(rowMissingShown(since, "b", 2_000), true);
  assert.equal(rowMissingShown(since, "a", 2_000), false);
});

Deno.test("rowMissingShown — only once the grace is over; an untracked card waits", () => {
  const since = new Map([["a", 1_000]]);
  assert.equal(rowMissingShown(since, "a", 1_000), false);
  assert.equal(rowMissingShown(since, "a", 1_000 + ROW_MISSING_GRACE_MS - 1), false);
  assert.equal(rowMissingShown(since, "a", 1_000 + ROW_MISSING_GRACE_MS), true);
  assert.equal(rowMissingShown(since, "z", 1_000_000), false);
});

Deno.test("nextRowMissingDue — the time until the soonest grace ends; null when none is waiting", () => {
  assert.equal(nextRowMissingDue(new Map(), 0), null);
  assert.equal(nextRowMissingDue(new Map([["a", -Infinity]]), 0), null);
  const since = new Map([["a", 1_000], ["b", 3_000], ["c", -Infinity]]);
  assert.equal(nextRowMissingDue(since, 2_000), ROW_MISSING_GRACE_MS - 1_000);
  assert.equal(nextRowMissingDue(since, 1_000 + ROW_MISSING_GRACE_MS), 2_000);
  assert.equal(nextRowMissingDue(since, 3_000 + ROW_MISSING_GRACE_MS), null);
});
