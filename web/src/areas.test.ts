import assert from "node:assert/strict";
import { test } from "node:test";
import { type Area, fromConfig, place, problem, snapped, toToml } from "./areas.ts";

const corners: [number, number][] = [[0, 0.5], [1, 0.5], [0.33333, 1.2]];
const zone = (name: string): Area => ({ kind: "zone", name, points: corners });
const mask: Area = { kind: "mask", name: "", points: corners };

test("corners stay on the picture", () => {
  assert.deepEqual([-0.2, 0.12345, 3].map(place), [0, 0.123, 1]);
});

test("corners close to the edge are on it", () => {
  assert.deepEqual([0.011, 0.5, 0.985].map(snapped), [0, 0.5, 1]);
});

test("writes what belongs into the configuration", () => {
  const area = "[[0.000, 0.500], [1.000, 0.500], [0.333, 1.000]]";
  assert.equal(
    toToml([mask, zone(' the "yard" ')], true),
    `only_zones = true\nmasks = [\n  ${area},\n]\nzones = [\n  { name = "the \\"yard\\"", area = ${area} },\n]`,
  );
  assert.equal(toToml([], true), "only_zones = false\nmasks = []\nzones = []");
});

test("tells what is missing", () => {
  assert.equal(problem([zone("a"), zone("b"), mask]), undefined);
  assert.match(problem([zone(" ")]) ?? "", /name/);
  assert.match(problem([zone("a"), zone("a ")]) ?? "", /same/);
  assert.match(problem([{ ...mask, points: corners.slice(1) }]) ?? "", /three/);
});

test("begins with what is there already", () => {
  const areas = fromConfig({ zones: [{ name: "a", area: corners }], masks: [corners], only_zones: false });
  assert.deepEqual(areas, [zone("a"), mask]);
});
