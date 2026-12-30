import test from "node:test";
import assert from "node:assert/strict";
import { choicesOf, waiting } from "../assets/grade.js";

test("what needs a look comes first, and what is settled does not come back", () => {
  const s = (id, grade, review, priority, outcome = "answer") => ({ id, grade, outcome, assessment: { review, priority } });
  const all = [s("plain", null, "ungraded", false), s("graded", "correct", null, false), s("broken", null, null, false, "failed"),
    s("stale", null, "stale", true), s("held", "uncertain", "verify", true), s("handed", null, "handoff", true, "escalate")];
  const ids = (done) => waiting(all, new Set(done)).map((x) => x.id);
  assert.deepEqual(ids([]), ["stale", "handed", "plain"]);
  assert.deepEqual(ids([all[3]]), ["handed", "plain"]);
});

test("a reply and a handoff are judged in their own words", () => {
  assert.deepEqual(choicesOf("answer"), ["correct", "incorrect", "uncertain"]);
  assert.deepEqual(choicesOf("escalate"), ["appropriate", "unnecessary", "uncertain"]);
});
