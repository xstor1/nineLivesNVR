import assert from "node:assert/strict";
import { test } from "node:test";
import type { Camera } from "./api.ts";
import { advance, beside, common, eventful, type Marks, players, playsAt, stage, steer, togetherLink, united } from "./together.ts";

const camera = (name: string, ...groups: string[]) => ({ name, groups }) as unknown as Camera;

test("a camera starts with others of its group", () => {
  const all = [camera("a", "In"), camera("b", "Out"), camera("c", "Out", "In"), camera("d"), camera("e", "Out"), camera("f", "Out"), camera("g", "Out")];
  const of = (i: number) => beside(all, all[i] as Camera);
  assert.deepEqual(of(4), ["e", "b", "c", "f"]);
  assert.deepEqual(of(3), ["d"]);
  assert.equal(togetherLink(["a", "b"], 5.5), "#together/5?camera=a&camera=b");
});

test("players are led back to the clock gently, and only jump if they are far away", () => {
  assert.equal(steer(0.03, 1), 1);
  assert.equal(steer(0.1, 1), 0.95);
  assert.equal(steer(-0.5, 1), 1.1);
  assert.equal(steer(0.5, 1), "wait");
  assert.equal(steer(-2, 1), "seek");
  assert.equal(steer(20, 1), "seek");
  // At four times the speed half a second is little.
  assert.equal(steer(0.2, 4), 1);
  assert.equal(steer(-4, 4), 1.1);
});

test("the bar shows what any of them recorded", () => {
  assert.deepEqual(united([[[0, 10_000], [50_000, 60_000]], [[5_000, 20_000], [61_000, 70_000]], []]), [[0, 20_000], [50_000, 70_000]]);
  assert.deepEqual(united([]), []);
  // The ranges of a camera are not changed by that.
  const own: [number, number][] = [[0, 10], [20, 30]];
  united([own]);
  assert.deepEqual(own, [[0, 10], [20, 30]]);
});

test("the clock passes over times without any recording", () => {
  const ranges: [number, number][] = [[0, 10_000], [50_000, 60_000]];
  assert.equal(advance(ranges, 1_000, 100), 1_100);
  assert.equal(advance(ranges, 9_950, 100), 50_000);
  assert.equal(advance(ranges, 59_950, 100), undefined);
  assert.ok(playsAt([[0, 10_000], [11_000, 20_000]], 10_500), "a player leaves out so little by itself");
  assert.ok(!playsAt(ranges, 20_000));
});

const mark = (from_ms: number, to_ms: number) => ({ from_ms, to_ms });

test("quiet times are left out, but not the seconds before an event", () => {
  const busy = eventful([mark(10_000, 12_000), mark(17_000, 18_000), mark(60_000, 61_000)]);
  assert.deepEqual(busy, [[6_000, 22_000], [56_000, 65_000]]);
  // Only what was recorded can be played.
  assert.deepEqual(common(busy, [[0, 8_000], [20_000, 58_000]]), [[6_000, 8_000], [20_000, 22_000], [56_000, 58_000]]);
  assert.equal(advance(busy, 22_000, 100), 56_000);
});

test("of many cameras those play that see something", () => {
  const all = ["a", "b", "c", "d", "e", "f"];
  const marks: Record<string, Marks> = { e: [mark(100_000, 110_000)], f: [mark(104_000, 120_000)] };
  const at = (ms: number, playing: string[]) => players(all, marks, ms, 1, playing, undefined, 3);
  assert.deepEqual(at(50_000, []), ["a", "b", "c"]);
  assert.deepEqual(at(95_000, ["a", "b", "c"]), ["a", "b", "e"], "it is loaded before it is needed");
  assert.deepEqual(at(105_000, ["a", "b", "e"]), ["a", "e", "f"]);
  assert.deepEqual(at(200_000, ["a", "e", "f"]), ["a", "e", "f"], "nothing is loaded without a reason");
  assert.deepEqual(players(["b", "a"], marks, 0, 1, [], undefined, 3), ["b", "a"]);
  // More see something than can play, and the large one is needed most.
  const busy = Object.fromEntries(all.map((n) => [n, [mark(0, 9_000)]]));
  assert.deepEqual(players(all, busy, 5_000, 1, ["a", "b", "c"], "f", 3), ["a", "b", "f"]);
});

test("the large picture goes where something happens, without haste", () => {
  const marks: Record<string, Marks> = { a: [mark(10_000, 30_000)], b: [mark(20_000, 25_000), mark(31_000, 40_000)], c: [mark(21_000, 22_000)] };
  let now = stage(["a", "b", "c"], marks, 0, 1);
  const seen: [number, string][] = [];
  for (let ms = 0; ms < 60_000; ms += 500) {
    const next = stage(["a", "b", "c"], marks, ms, 1, now);
    if (next && next.camera !== seen.at(-1)?.[1]) seen.push([ms, next.camera]);
    now = next;
  }
  assert.deepEqual(seen, [[0, "a"], [20_000, "b"], [23_000, "c"], [26_500, "b"], [29_500, "a"], [32_500, "b"]]);
  assert.equal(now?.camera, "b", "it stays when nothing happens");
  assert.equal(stage(["a", "b", "c"], marks, 12_000, 1, now)?.camera, "a", "after a jump at once");
  assert.equal(stage(["a"], marks, 45_000, 1, now)?.camera, "a", "the other one was taken away");
  assert.equal(stage([], marks, 0, 1), undefined);
});
