import assert from "node:assert/strict";
import { test } from "node:test";
import type { Usage } from "./api.ts";
import { days, many, pace, room, size } from "./storage.ts";
import { DAY, HOUR } from "./time.ts";

const GB = 1e9;
const NOW = 1_800_000_000_000;
const camera = (more: Partial<Usage> = {}): Usage => ({
  name: "gate",
  title: "Gate",
  bytes: 100 * GB,
  day_bytes: 10 * GB,
  oldest_ms: NOW - 10 * DAY,
  keep_days: null,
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

test("the pace of a new camera is not judged by a whole day", () => {
  assert.equal(pace(camera(), NOW), 10 * GB);
  assert.equal(pace(camera({ oldest_ms: NOW - 6 * HOUR }), NOW), 40 * GB);
  assert.equal(pace(camera({ oldest_ms: NOW - HOUR / 2 }), NOW), undefined);
});

test("the limit or the disk decides how much may be kept", () => {
  assert.equal(room(storage([camera()]), 250 * GB), 300 * GB);
  assert.equal(room(storage([camera()], 200 * GB), 250 * GB), 200 * GB);
  assert.equal(room(storage([]), 10 * GB), 0);
});

test("tells for how long the disk is enough", () => {
  const free = 250 * GB;
  assert.equal(days(storage([camera()]), free, NOW), 30);
  assert.equal(days(storage([camera({ keep_days: 20 })]), free, NOW), Infinity);
  assert.equal(days(storage([camera({ keep_days: 40 })]), free, NOW), 30);
  // 200 GB for two cameras and 10 days, then 200 GB more for only one of them.
  const two = storage([camera(), camera({ keep_days: 10 })]);
  assert.equal(days(two, free, NOW), 30);
  assert.equal(days(storage([]), free, NOW), undefined);
  // One that is not recorded any more needs nothing new.
  assert.equal(days(storage([camera({ day_bytes: 0 })]), free, NOW), undefined);
});

test("days are rounded so that they are easy to read", () => {
  assert.deepEqual([0.4, 1.1, 2.4, 9.7, 29.6].map(many), ["less than a day", "1 day", "2.5 days", "9.5 days", "30 days"]);
});
