import assert from "node:assert/strict";
import { test } from "node:test";
import { failing } from "./disk.ts";

test("errors of a disk come with a time and advice", () => {
  const now = new Date(2026, 11, 25, 12).getTime();
  const one = { count: 1, last_ms: now - 36e5, kind: "timeout" as const };
  assert.match(failing(one, now), /^One error at 11:00: it did not answer in time\. Copy/);
  assert.match(failing({ ...one, count: 3, kind: "link" }, now), /^3 errors, the last at 11:00: .*cable/);
});
