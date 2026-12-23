import assert from "node:assert/strict";
import { test } from "node:test";
import { ceiling, count, facts, highest, lines, megabits, percent, rate, skipped, speed } from "./system.ts";

test("numbers are short and what is not known is a dash", () => {
  assert.deepEqual([0, 0.004, 0.126, 1, null, undefined].map(percent), ["0 %", "<1 %", "13 %", "100 %", "–", "–"]);
  assert.deepEqual([0, 20_000, 340_000, 45_300_000, null].map(speed), ["0 MB/s", "0 MB/s", "0.3 MB/s", "45 MB/s", "–"]);
  assert.equal(megabits(136_400_000), "136 Mbit/s");
  assert.equal(rate(12.04), "12.0");
  assert.equal(count(17_241.4), "17,241");
  assert.equal(facts("a", null, "", false, "b"), "a · b");
});

test("skipped pictures are a share of the chosen ones", () => {
  const camera = { name: "a", title: "A", fps: 12, bits_per_s: 1, lost_per_min: 0, watched_fps: 5, model_fps: 1, dropped_fps: 0.5 };
  assert.equal(skipped(camera), 0.1);
  assert.equal(skipped({ ...camera, watched_fps: 0 }), null);
  assert.equal(skipped({ ...camera, watched_fps: null, dropped_fps: null }), null);
});

test("the scale is a round number above everything", () => {
  assert.equal(ceiling([null, 34e6, 12e6], 10e6), 50e6);
  assert.equal(ceiling([null], 10e6), 10e6);
  assert.equal(ceiling([101], 1), 200);
  assert.equal(highest([null]), null);
  assert.equal(highest([1, null, 3]), 3);
});

test("a line is broken where nothing was measured", () => {
  const { line, area } = lines([0, 1, null, 0.5, null], 1);
  assert.equal(line, "M10.00 100.00L30.00 0.00M60.00 50.00L80.00 50.00");
  assert.equal(area, "M10.00 100L10.00 100.00L30.00 0.00L30.00 100ZM60.00 100L60.00 50.00L80.00 50.00L80.00 100Z");
  assert.deepEqual(lines([null, null], 1), { line: "", area: "" });
  // More than the most stays in the picture.
  assert.equal(lines([3], 1).line, "M0.00 0.00L100.00 0.00");
});
