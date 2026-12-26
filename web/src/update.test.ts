import assert from "node:assert/strict";
import { test } from "node:test";
import { stepOf, told, type UpdateState } from "./update.ts";

const now = 1_800_000_000_000;
const known = {
  possible: true,
  version: "aaa1111",
  now_ms: now,
  newest: "aaa1111",
  count: 0,
  news: [],
  looked_ms: now - 60_000,
  problem: null,
  running_ms: null,
  asked_ms: null,
  looking_ms: null,
  ended_ms: null,
  failed: null,
} satisfies UpdateState;
const step = (more: Partial<typeof known> | Record<string, unknown>) => stepOf({ ...known, ...more } as UpdateState, "aaa1111");

test("an update is followed from the offer to the new version", () => {
  assert.equal(stepOf({ possible: false, version: "aaa1111" }, "aaa1111"), "none");
  assert.equal(step({ newest: null }), "unknown");
  assert.equal(step({}), "newest");
  assert.equal(step({ looking_ms: now - 1000 }), "newest");
  assert.equal(step({ newest: "bbb2222", count: 2 }), "new");
  assert.equal(step({ count: 2, asked_ms: now - 1000 }), "running");
  assert.equal(step({ count: 2, running_ms: now - 600_000 }), "running");
  assert.equal(step({ version: "bbb2222", running_ms: now - 600_000 }), "running");
  assert.equal(step({ version: "bbb2222" }), "done");
  // The server has come back without the helper.
  assert.equal(stepOf({ possible: false, version: "bbb2222" }, "aaa1111"), "done");
});

test("a request that nobody hears is told", () => {
  assert.equal(step({ count: 2, asked_ms: now - 31_000 }), "deaf");
  assert.equal(step({ looking_ms: now - 31_000 }), "deaf");
  // It has begun, only the request is still there.
  assert.equal(step({ asked_ms: now - 31_000, running_ms: now - 30_000 }), "running");
});

test("changes are counted in words", () => {
  assert.match(told({ ...known, count: 1 }, "new", now), /one change:/);
  assert.match(told({ ...known, count: 12 }, "new", now), /12 changes:/);
  assert.match(told(known, "newest", now), /newest one\. Looked/);
});
