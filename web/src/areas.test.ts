import assert from "node:assert/strict";
import { test } from "node:test";
import { type Area, forConfig, fromConfig, place, problem, snapped } from "./areas.ts";

const corners: [number, number][] = [[0, 0.5], [1, 0.5], [0.33333, 1.2]];
const zone = (name: string): Area => ({ kind: "zone", name, points: corners, stay: "" });
const mask: Area = { kind: "mask", name: "", points: corners, stay: "" };

test("corners stay on the picture", () => {
  assert.deepEqual([-0.2, 0.12345, 3].map(place), [0, 0.123, 1]);
});

test("corners close to the edge are on it", () => {
  assert.deepEqual([0.011, 0.5, 0.985].map(snapped), [0, 0.5, 1]);
});

test("saves tidy areas", () => {
  const area = [[0, 0.5], [1, 0.5], [0.333, 1]];
  assert.deepEqual(forConfig([mask, zone(" yard ")], true), { only_zones: true, masks: [area], zones: [{ name: "yard", area }] });
  assert.equal(forConfig([{ ...zone("yard"), stay: "2,5" }], false).zones[0]?.stay_s, 2.5);
  assert.deepEqual(forConfig([], true), { only_zones: false, masks: [], zones: [] });
});

test("tells what is missing", () => {
  assert.equal(problem([zone("a"), zone("b"), mask]), undefined);
  assert.match(problem([zone(" ")]) ?? "", /name/);
  assert.match(problem([zone("a"), zone("a ")]) ?? "", /same/);
  assert.match(problem([{ ...zone("a"), stay: "x" }]) ?? "", /seconds/);
  assert.match(problem([{ ...mask, points: corners.slice(1) }]) ?? "", /three/);
});

test("begins with what is there already", () => {
  const areas = fromConfig({ zones: [{ name: "a", area: corners }], masks: [corners], only_zones: false });
  assert.deepEqual(areas, [zone("a"), mask]);
});
