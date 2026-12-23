import assert from "node:assert/strict";
import { test } from "node:test";
import { LEAD } from "./events.ts";
import type { Found } from "./api.ts";
import { motionText, movements, nextMotion, partBetween, REACH, reach, surroundings } from "./motion.ts";
import type { Range } from "./time.ts";

const NOW = new Date(2026, 11, 5, 14, 0).getTime();
const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 1e-9, `${a} is not ${b}`);

test("a part can be drawn from any corner and stays in the picture", () => {
  const part = partBetween([0.5, 0.75], [0.25, 0.25]);
  assert.deepEqual(part, { x: 0.25, y: 0.25, w: 0.25, h: 0.5 });
  const outside = partBetween([0.5, 0.5], [1.5, -1]);
  assert.deepEqual(outside, { x: 0.5, y: 0, w: 0.5, h: 0.5 });
});

test("a tap means what is around it", () => {
  const part = partBetween([0.5, 0.5], [0.505, 0.5]);
  near(part.x, 0.45);
  near(part.w, 0.1);
  const corner = partBetween([1, 1], [1, 1]);
  near(corner.w, 0.05);
  assert.ok(corner.x + corner.w <= 1);
});

test("next and previous step from one motion to another", () => {
  const ranges: Range[] = [[100_000, 110_000], [200_000, 260_000], [400_000, 410_000]];
  // As it is after a jump to the second one.
  const at = 200_000 - LEAD;
  assert.equal(nextMotion(ranges, at, 1), 400_000);
  assert.equal(nextMotion(ranges, at, -1), 100_000);
  // The video may begin a little earlier than asked.
  assert.equal(nextMotion(ranges, at - 1500, 1), 400_000);
  // Later in it, back is its beginning.
  assert.equal(nextMotion(ranges, 240_000, -1), 200_000);
  assert.equal(nextMotion(ranges, 500_000, 1), undefined);
  assert.equal(nextMotion(ranges, 50_000, -1), undefined);
  // What is asked for contains what can be found.
  assert.ok(reach(at, 1, NOW)[0] <= 400_000);
  assert.ok(reach(240_000, -1, NOW)[1] > 200_000);
  assert.equal(reach(NOW, -1, NOW)[0], NOW - REACH);
});

test("the result is told in words", () => {
  const bar: Range = [NOW - 3_600_000, NOW];
  const text = (ranges: Range[], since: number | null = 0) => motionText(ranges, bar, since, NOW);
  assert.equal(text([]), "None on the time bar");
  assert.equal(text([[NOW - 5000, NOW], [0, 5]]), "Once on the time bar");
  assert.equal(text([[NOW - 5000, NOW], [NOW - 90_000, NOW - 80_000]]), "2 times on the time bar");
  assert.match(text([], NOW - 60_000), /None on the time bar, known since .*13:59/);
  assert.equal(text([], null), "No motion was remembered yet.");
});

test("the picture of a part shows some of what is around it", () => {
  const middle = surroundings({ x: 0.4, y: 0.4, w: 0.2, h: 0.1 });
  near(middle.x, 0.32);
  near(middle.y, 0.27);
  near(middle.w, 0.36);
  near(middle.h, 0.36);
  assert.deepEqual(surroundings({ x: 0.95, y: 0, w: 0.05, h: 0.05 }), { x: 0.75, y: 0, w: 0.25, h: 0.25 });
  assert.deepEqual(surroundings({ x: 0, y: 0.1, w: 0.9, h: 0.5 }), { x: 0, y: 0, w: 1, h: 1 });
});

test("a motion is explained by what was seen in that part", () => {
  const event = (id: number, start_ms: number, x: number) => ({ id, start_ms, last_ms: start_ms + 5000, area: { x, y: 0.5, w: 0.1, h: 0.1 } }) as Found;
  const part = { x: 0.5, y: 0.4, w: 0.2, h: 0.3 };
  const events = [event(1, 10_000, 0.1), event(2, 12_000, 0.6), event(3, 90_000, 0.1)];
  const found = movements([[10_000, 20_000], [50_000, 60_000], [88_000, 91_000]], events, part);
  assert.deepEqual(found.map((m) => [m.range[0], m.event?.id, m.here]), [[88_000, 3, false], [50_000, undefined, false], [10_000, 2, true]]);
});
