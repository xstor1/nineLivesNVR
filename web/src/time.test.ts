import assert from "node:assert/strict";
import { test } from "node:test";
import {
  clock,
  covers,
  DAY,
  fromDay,
  gaps,
  gridColumns,
  HOUR,
  MINUTE,
  moment,
  month,
  nearestRecorded,
  onDay,
  parseClock,
  positionOf,
  type Range,
  recordedAt,
  startOfDay,
  ticks,
  timeOf,
  view,
  wallColumns,
  when,
  withClock,
} from "./time.ts";

const at = (month: number, day: number, h = 0, m = 0, s = 0) => new Date(2026, month - 1, day, h, m, s).getTime();

test("days follow the calendar, not 24 hours", () => {
  // Meaningful in zones with summer time; run it with TZ=Europe/Prague.
  assert.equal(startOfDay(at(3, 29, 12), 1), at(3, 30));
  assert.equal(startOfDay(at(3, 29, 12), -29), at(2, 28));
  assert.equal(onDay(at(3, 30, 11, 8, 24), at(3, 28)), at(3, 28, 11, 8, 24));
  const day = view(at(3, 29, 12), DAY);
  assert.deepEqual(day, [at(3, 29), at(3, 30)]);
  assert.deepEqual(
    ticks(day, 400).map((t) => clock(t, false)),
    ["00:00", "06:00", "12:00", "18:00"],
  );
});

test("labels of the bar never touch", () => {
  for (const width of [320, 1020, 2400]) {
    for (const span of [10 * MINUTE, 25 * MINUTE, HOUR, 6 * HOUR, DAY]) {
      const range = view(at(12, 22, 11, 8), span);
      const list = ticks(range, width);
      assert.ok(list.length > 1, `${width} ${span}`);
      const step = Math.min(...list.slice(1).map((t, i) => t - (list[i] ?? 0)));
      assert.ok((step / (range[1] - range[0])) * width >= 72, `${width} ${span}`);
    }
  }
});

test("a typed time is understood", () => {
  assert.deepEqual(parseClock("14:30"), [14, 30, 0]);
  assert.deepEqual(parseClock(" 9:05:07 "), [9, 5, 7]);
  assert.deepEqual(parseClock("1430"), [14, 30, 0]);
  assert.deepEqual(parseClock("930"), [9, 30, 0]);
  assert.deepEqual(parseClock("14.30"), [14, 30, 0]);
  assert.deepEqual(parseClock("21"), [21, 0, 0]);
  for (const bad of ["", "24:00", "12:60", "noon", "1:2:3:4", "-1:00", "12:"]) {
    assert.equal(parseClock(bad), undefined, bad);
  }
  assert.equal(withClock(at(12, 3, 20), [9, 30, 0]), at(12, 3, 9, 30));
});

test("an old time says its day", () => {
  const now = at(12, 22, 14, 32);
  assert.equal(moment(at(12, 22, 13, 20), now), "13:20");
  assert.equal(moment(at(12, 22, 23, 59), now), "23:59");
  assert.equal(moment(at(12, 23, 0, 0), now), "tomorrow 00:00");
  assert.equal(moment(at(12, 29, 8, 0), now), "December 29, 08:00");
  assert.equal(moment(at(12, 21, 23, 59), now), "yesterday 23:59");
  assert.equal(moment(at(12, 19, 8, 0), now), "December 19, 08:00");
  assert.equal(moment(new Date(2025, 11, 31, 8).getTime(), now), "December 31, 2025, 08:00");
});

test("the calendar starts on Monday", () => {
  const december = month(at(12, 22));
  assert.equal(december.days.length, 31);
  assert.equal(december.empty, 1);
  assert.equal(month(at(2, 10)).days.length, 28);
  assert.equal(month(at(2, 10)).empty, 6);
});

test("gaps are what lies between recordings", () => {
  const ranges: Range[] = [
    [100, 200],
    [300, 400],
  ];
  assert.deepEqual(gaps(ranges, [0, 500]), [
    [0, 100],
    [200, 300],
    [400, 500],
  ]);
  assert.deepEqual(gaps(ranges, [120, 250]), [[200, 250]]);
  assert.deepEqual(gaps(ranges, [310, 390]), []);
  assert.deepEqual(gaps([], [0, 10]), [[0, 10]]);
  assert.equal(recordedAt(ranges, 200), false);
  assert.equal(recordedAt(ranges, 300), true);
});

test("a click into a gap moves to the next recording", () => {
  const ranges: Range[] = [
    [100, 200],
    [300, 400],
  ];
  assert.equal(nearestRecorded(ranges, 150), 150);
  assert.equal(nearestRecorded(ranges, 250), 300);
  assert.equal(nearestRecorded(ranges, 50), 100);
  assert.equal(nearestRecorded(ranges, 400), undefined);
});

test("a wall uses the screen well", () => {
  assert.equal(wallColumns(16, 1920, 1080), 4);
  assert.equal(wallColumns(9, 1920, 1080), 3);
  assert.equal(wallColumns(8, 1920, 1000), 3);
  assert.equal(wallColumns(8, 390, 780), 2);
  assert.equal(wallColumns(1, 1920, 1080), 1);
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
  assert.equal(covers(pieces, 1_013_000), true);
  assert.equal(covers(pieces, 1_050_000), false);
  assert.equal(covers(pieces, 1_110_000), false);
});

test("a sentence with a time is a sentence", () => {
  const now = new Date(2026, 11, 22, 13).getTime();
  assert.equal(when(new Date(2026, 11, 22, 9, 5).getTime(), now), "at 09:05");
  assert.equal(when(new Date(2026, 11, 21, 9, 5).getTime(), now), "yesterday at 09:05");
  assert.equal(when(new Date(2026, 11, 2, 9, 5).getTime(), now), "on December 2 at 09:05");
  assert.equal(fromDay(new Date(2026, 11, 2, 9, 5).getTime(), now), "from Wed, Dec 2");
});

test("a day of live video ends now", () => {
  const now = new Date(2026, 11, 22, 0, 30).getTime();
  assert.deepEqual(view(now, DAY, true), [now - DAY, now]);
  assert.deepEqual(view(now, HOUR, true), view(now, HOUR));
});

test("the last row is not left almost empty", () => {
  const columns = (count: number, width = 1856) => gridColumns(count, width, 300, 16);
  assert.deepEqual([12, 5, 32, 7, 16].map((n) => columns(n)), [4, 5, 4, 4, 4]);
  assert.equal(columns(12, 940), 3);
  assert.equal(columns(3, 500), 1);
});
