import assert from "node:assert/strict";
import { test } from "node:test";
import type { Camera } from "./api.ts";
import { advance, beside, playsAt, steer, togetherLink, united } from "./together.ts";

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
