import assert from "node:assert/strict";
import { test } from "node:test";
import { advice, byChance, ceiling, count, facts, highest, lines, megabits, percent, rate, sharing, skipped, speed, waiting } from "./system.ts";

test("numbers are short and what is not known is a dash", () => {
  assert.deepEqual([0, 0.004, 0.126, 1, null, undefined].map(percent), ["0 %", "<1 %", "13 %", "100 %", "–", "–"]);
  assert.deepEqual([0, 20_000, 340_000, 45_300_000, null].map(speed), ["0 MB/s", "0 MB/s", "0.3 MB/s", "45 MB/s", "–"]);
  assert.equal(megabits(136_400_000), "136 Mbit/s");
  assert.equal(rate(12.04), "12.0");
  assert.equal(count(17_241.4), "17,241");
  assert.equal(facts("a", null, "", false, "b"), "a · b");
});

test("skipped pictures are a share of the chosen ones", () => {
  const camera = { name: "a", title: "A", fps: 12, bits_per_s: 1, lost: 0, watched_fps: 5, model_fps: 1, dropped_fps: 0.5 };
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

const losing = (title: string, steps: number[]) => ({
  name: title.toLowerCase(),
  title,
  lost: Array.from({ length: 48 }, (_, i) => (steps.includes(i) ? 1270 : 0)),
});

test("chance is counted like drawing from a bag", () => {
  assert.ok(Math.abs(byChance(4, 2, 2, 2) - 1 / 6) < 1e-9);
  assert.ok(Math.abs(byChance(4, 2, 2, 0) - 1) < 1e-9);
  assert.ok(Math.abs(byChance(48, 48, 5, 5) - 1) < 1e-9);
});

test("cameras that lose packets at the same times are named together", () => {
  // Much like two real ones in one morning.
  const bins = losing("Bins", [30, 32, 33, 34, 35, 36, 40]);
  const drive = losing("Drive", [30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40]);
  const room = losing("Room", [2, 5, 11, 29, 39]);
  const quiet = ["A", "B", "C", "D"].map((t) => losing(t, []));
  assert.deepEqual(sharing([bins, room, drive, ...quiet]), [["Bins", "Drive"]]);
  assert.match(advice([bins, room, drive, ...quiet])[0] ?? "", /^Bins and Drive lose packets at the same times\. .* only they share/);
  assert.deepEqual(advice([room, ...quiet]), []);
  // Once or twice is no pattern, and who always loses shares nothing with anybody.
  assert.deepEqual(sharing([losing("A", [5, 6]), losing("B", [5, 6])]), []);
  const always = losing("Always", Array.from({ length: 48 }, (_, i) => i));
  assert.deepEqual(sharing([always, bins]), []);
});

test("if most cameras lose together it is not about one of them", () => {
  const all = ["A", "B", "C", "D"].map((t) => losing(t, [3, 4, 5, 6]));
  assert.equal(advice([...all, losing("E", [])]).length, 1);
  assert.match(advice(all)[0] ?? "", /^Most cameras .* this computer/);
});

test("it is said how close the disk was to losing video", () => {
  const now = new Date(2026, 11, 25, 12).getTime();
  const text = (fullest: number) => waiting({ since_ms: now - 36e5, fullest, at_ms: now - 6e4 }, now);
  assert.match(text(0), /hardly anything had to wait\.$/);
  assert.match(text(0.14), /at most 14 % of it was needed, [^.]*\.$/);
  assert.match(text(0.8), /80 % .* video gets lost/);
});
