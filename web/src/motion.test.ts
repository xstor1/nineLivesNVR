import assert from "node:assert/strict";
import { test } from "node:test";
import { LEAD } from "./events.ts";
import { motionText, nextMotion, partBetween, REACH, reach } from "./motion.ts";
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
