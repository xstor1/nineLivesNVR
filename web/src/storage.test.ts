import assert from "node:assert/strict";
import { test } from "node:test";
import type { Usage } from "./api.ts";
import { days, many, pace, room, size, unknown } from "./storage.ts";
import { DAY, HOUR } from "./time.ts";

const GB = 1e9;
const NOW = 1_800_000_000_000;
const camera = (more: Partial<Usage> = {}): Usage => ({
  name: "gate",
  title: "Gate",
  bytes: 100 * GB,
  day_bytes: 10 * GB,
  day_ms: DAY,
  oldest_ms: NOW - 10 * DAY,
  keep_days: null,
  keep_motion_days: null,
  keep_events_days: null,
  ...more,
});
const storage = (cameras: Usage[], max: number | null = null) => ({
  cameras,
  max_bytes: max,
  min_free_bytes: 50 * GB,
});

test("sizes are short", () => {
  assert.deepEqual(
    [0, 4e6, 1.24e9, 45.6e9, 999.6e9, 3.21e12].map(size),
    ["0 MB", "4 MB", "1.2 GB", "46 GB", "1.0 TB", "3.2 TB"],
  );
});

test("the pace is judged only by the time that was recorded", () => {
  assert.equal(pace(camera()), 10 * GB);
  assert.equal(pace(camera({ day_ms: 6 * HOUR })), 40 * GB);
  assert.equal(pace(camera({ day_ms: HOUR / 2 })), undefined);
});

test("names the cameras that cannot be judged", () => {
  const some = storage([camera(), camera({ name: "yard", day_ms: 0 })]);
  assert.deepEqual(unknown(["gate", "yard", "new"], some), ["yard", "new"]);
});

test("the limit or the disk decides how much may be kept", () => {
  assert.equal(room(storage([camera()]), 250 * GB), 300 * GB);
  assert.equal(room(storage([camera()], 200 * GB), 250 * GB), 200 * GB);
  assert.equal(room(storage([]), 10 * GB), 0);
});

test("tells for how long the disk is enough", () => {
  const free = 250 * GB;
  assert.equal(days(storage([camera()]), free), 30);
  assert.equal(days(storage([camera({ keep_days: 20 })]), free), Infinity);
  assert.equal(days(storage([camera({ keep_days: 40 })]), free), 30);
  // 200 GB for two cameras and 10 days, then 200 GB more for only one of them.
  const two = storage([camera(), camera({ keep_days: 10 })]);
  assert.equal(days(two, free), 30);
  assert.equal(days(storage([]), free), undefined);
  // Neither a camera that is off nor one that was removed needs anything new.
  assert.equal(days(storage([camera({ day_bytes: 0, day_ms: 0 })]), free), undefined);
  assert.equal(days(storage([camera(), camera({ title: null })]), free), 40);
});

test("days are rounded so that they are easy to read", () => {
  assert.deepEqual([0.4, 1.1, 2.4, 9.7, 29.6].map(many), ["less than a day", "1 day", "2.5 days", "9.5 days", "30 days"]);
});
