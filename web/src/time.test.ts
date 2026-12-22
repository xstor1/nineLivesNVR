import assert from "node:assert/strict";
import { test } from "node:test";
import { dayValue, nearestRecorded, parseDay, positionOf, startOfDay, timeOf } from "./time.ts";

test("days follow the calendar, not 24 hours", () => {
  // Meaningful in zones with summer time; CI also runs with TZ=Europe/Prague.
  const day = new Date(2026, 2, 29, 12).getTime();
  assert.equal(new Date(startOfDay(day, 1)).getHours(), 0);
  assert.equal(dayValue(startOfDay(day, 1)), "2026-03-30");
  assert.equal(dayValue(startOfDay(day, -29)), "2026-02-28");
  assert.equal(parseDay("2026-03-29"), startOfDay(day));
  assert.equal(parseDay(""), undefined);
});

test("a click into a gap moves to the next recording", () => {
  const ranges: [number, number][] = [
    [100, 200],
    [300, 400],
  ];
  assert.equal(nearestRecorded(ranges, 150), 150);
  assert.equal(nearestRecorded(ranges, 250), 300);
  assert.equal(nearestRecorded(ranges, 50), 100);
  assert.equal(nearestRecorded(ranges, 400), undefined);
});

test("player position and wall clock convert over gaps", () => {
  const pieces = [
    { start: 0, duration: 10, programDateTime: 1_000_000 },
    { start: 10, duration: 10, programDateTime: 1_010_000 },
    { start: 20, duration: 10, programDateTime: 1_100_000 },
  ];
  assert.equal(positionOf(pieces, 1_013_000), 13);
  assert.equal(positionOf(pieces, 1_050_000), 20);
  assert.equal(positionOf(pieces, 1_105_000), 25);
  assert.equal(positionOf(pieces, 0), 0);
  assert.equal(timeOf(pieces, 13), 1_013_000);
  assert.equal(timeOf(pieces, 25), 1_105_000);
  assert.equal(timeOf([], 5), undefined);
});
