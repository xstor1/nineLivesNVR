import assert from "node:assert/strict";
import { test } from "node:test";
import { around, aroundEvent, fileName, lasts, LONGEST, moveEnd, moveStart, refused } from "./save.ts";

const now = 10_000_000;

test("a minute around the moment, nothing from the future", () => {
  assert.deepEqual(around(5_000_000, now), [4_970_000, 5_030_000]);
  assert.deepEqual(around(now, now), [now - 60_000, now]);
});

test("an event is saved with its surroundings", () => {
  assert.deepEqual(aroundEvent({ start_ms: 100_000, last_ms: 120_000 }, now), [95_000, 125_000]);
  assert.deepEqual(aroundEvent({ start_ms: 100_000, last_ms: 120_000 }, 121_000), [95_000, 121_000]);
  assert.deepEqual(aroundEvent({ start_ms: 5000, last_ms: 9 * LONGEST }, 99 * LONGEST), [0, LONGEST]);
});

test("an end that passes the other one takes it along", () => {
  assert.deepEqual(moveStart([1000, 61_000], 31_000, now), [31_000, 61_000]);
  assert.deepEqual(moveStart([1000, 61_000], 100_000, now), [100_000, 160_000]);
  assert.deepEqual(moveStart([1000, 61_000], now - 5000, now), [now - 5000, now]);
  assert.deepEqual(moveEnd([100_000, 160_000], 130_000), [100_000, 130_000]);
  assert.deepEqual(moveEnd([100_000, 160_000], 50_000), [-10_000, 50_000]);
  const [from, to] = moveStart([0, 9 * LONGEST], 9 * LONGEST, 99 * LONGEST);
  assert.equal(to - from, LONGEST, "never longer than what can be saved");
});

test("an hour stays an hour with times from a player", () => {
  const [from, to] = moveStart([0, 9 * LONGEST], 9 * LONGEST + 0.4, 99 * LONGEST);
  assert.equal(Math.ceil(to) - Math.floor(from), LONGEST);
  const [a, b] = moveEnd([5 * LONGEST, 9 * LONGEST], 4 * LONGEST + 0.7);
  assert.equal(Math.ceil(b) - Math.floor(a), LONGEST);
});

test("lengths are written as people say them", () => {
  assert.equal(lasts(300), "1 s");
  assert.equal(lasts(59_000), "59 s");
  assert.equal(lasts(60_000), "1 min");
  assert.equal(lasts(80_400), "1 min 20 s");
  assert.equal(lasts(3_600_000), "1 h");
  assert.equal(lasts(5_400_000), "1 h 30 min");
});

test("names of files work on every system", () => {
  const ms = new Date(2026, 11, 24, 14, 30, 5).getTime();
  assert.equal(fileName("Gate", ms, "mp4"), "Gate 2026-12-24 14.30.05.mp4");
  assert.equal(fileName("Yard: A/B\n?", ms, "jpg"), "Yard A B 2026-12-24 14.30.05.jpg");
  assert.equal(fileName("///", ms, "jpg"), "Camera 2026-12-24 14.30.05.jpg");
  assert.equal(fileName("Příjezd", ms, "jpg"), "Příjezd 2026-12-24 14.30.05.jpg");
});

test("what is too long for a download may still be kept", () => {
  const hour = 3_600_000;
  assert.deepEqual(refused(hour, true, true), { download: "", keep: "" });
  assert.deepEqual(refused(hour + 1, true, true), { download: "More than an hour can only be kept on the server.", keep: "" });
  assert.equal(refused(hour + 1, true, false).download, "At most one hour at once.");
  assert.equal(refused(24 * hour + 1, true, true).keep, "At most 24 hours at once.");
  assert.equal(refused(hour, false, true).keep, "Nothing was recorded in this part.");
});
