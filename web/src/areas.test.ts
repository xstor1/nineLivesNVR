import assert from "node:assert/strict";
import { test } from "node:test";
import type { Points } from "./api.ts";
import { around, type Area, changes, forConfig, fromConfig, isAside, place, problem, snapped } from "./areas.ts";

const corners: [number, number][] = [[0, 0.5], [1, 0.5], [0.33333, 1.2]];
const zone = (name: string): Area => ({ kind: "zone", name, points: corners, stay: "", sides: ["", ""], objects: [] });
const mask: Area = { kind: "mask", name: "", points: corners, stay: "", sides: ["", ""], objects: [] };

test("corners stay on the picture", () => {
  assert.deepEqual([-0.2, 0.12345, 3].map(place), [0, 0.123, 1]);
});

test("corners close to the edge are on it", () => {
  assert.deepEqual([0.011, 0.5, 0.985].map(snapped), [0, 0.5, 1]);
});

test("saves tidy areas", () => {
  const area = [[0, 0.5], [1, 0.5], [0.333, 1]];
  assert.deepEqual(forConfig([mask, zone(" yard ")], true), { only_zones: true, masks: [area], ignore: [], zones: [{ name: "yard", area }] });
  assert.equal(forConfig([{ ...zone("yard"), stay: "2,5" }], false).zones[0]?.stay_s, 2.5);
  assert.deepEqual(forConfig([], true), { only_zones: false, masks: [], ignore: [], zones: [] });
  const cats: Area = { ...mask, objects: ["cat"] };
  assert.deepEqual(forConfig([mask, cats], false), { only_zones: false, masks: [area], ignore: [{ objects: ["cat"], area }], zones: [] });
});

test("tells what is missing", () => {
  assert.equal(problem([zone("a"), zone("b"), mask]), undefined);
  assert.match(problem([zone(" ")]) ?? "", /name/);
  assert.match(problem([zone("a"), zone("a ")]) ?? "", /same/);
  assert.match(problem([{ ...zone("a"), stay: "x" }]) ?? "", /seconds/);
  assert.match(problem([{ ...mask, points: corners.slice(1) }]) ?? "", /three/);
});

test("begins with what is there already", () => {
  const areas = fromConfig({ zones: [{ name: "a", area: corners }], masks: [corners], ignore: [{ objects: ["car"], area: corners }], only_zones: false });
  assert.deepEqual(areas, [zone("a"), mask, { ...mask, objects: ["car"] }]);
});

test("what is never there is ignored where it stood", () => {
  const box = { x: 0.4, y: 0.6, w: 0.2, h: 0.3 };
  assert.deepEqual(around({ object: "car", area: box }, ["person", "car", "truck"]), {
    objects: ["car", "truck"],
    area: [[0.45, 0.85], [0.55, 0.85], [0.55, 0.95], [0.45, 0.95]],
  });
  assert.deepEqual(around({ object: "cat", area: { ...box, h: 0.4 } }, ["cat"]).area[2], [0.55, 1]);
});

test("a suggestion that was put aside comes back if it goes on", () => {
  const day = 86_400_000;
  const mistake = { camera: "bedroom", object: "car", objects: ["car"], count: 9, first_ms: 0, last_ms: 10 * day, event: 1, area: corners } as const;
  const m = { ...mistake, objects: [...mistake.objects] };
  assert.equal(isAside(m, {}), false);
  assert.equal(isAside(m, { "bedroom/car": 9 * day }), true);
  assert.equal(isAside(m, { "bedroom/car": 2 * day }), false);
  assert.equal(isAside(m, { "bedroom/cat": 9 * day }), false);
});

test("saving leaves alone what was not changed here", () => {
  const old = forConfig([zone("a"), mask], false);
  const renamed = forConfig([zone("b"), mask], false);
  assert.deepEqual(changes(old, renamed), { zones: renamed.zones });
  const more = forConfig([zone("a"), mask, { ...mask, objects: ["car"] }], false);
  assert.deepEqual(changes(old, more), { ignore: more.ignore });
  assert.deepEqual(changes(old, old), {});
});

test("speed needs a rectangle on the road and both sides", () => {
  const road: Points = [[0.4, 0.3], [0.6, 0.3], [0.9, 0.9], [0.1, 0.9]];
  const measured = (points: Points, sides: [string, string]) => ({ ...zone("road"), points, sides });
  const good = measured(road, ["6", "20,5"]);
  assert.equal(problem([good]), undefined);
  assert.deepEqual(forConfig([good], false).zones[0]?.size_m, [6, 20.5]);
  assert.deepEqual(fromConfig(forConfig([good], false))[0]?.sides, ["6", "20.5"]);
  assert.equal("size_m" in (forConfig([zone("yard")], false).zones[0] ?? {}), false);
  assert.match(problem([measured(road, ["6", ""])]) ?? "", /both sides/);
  assert.match(problem([measured(road, ["6", "x"])]) ?? "", /both sides/);
  assert.match(problem([measured(road.slice(0, 3), ["6", "20"])]) ?? "", /four corners/);
  const [a, b, c, d] = road as [[number, number], [number, number], [number, number], [number, number]];
  // Crossed, and with a corner that goes inwards.
  assert.match(problem([measured([a, c, b, d], ["6", "20"])]) ?? "", /four corners/);
  assert.match(problem([measured([a, b, [0.5, 0.4], d], ["6", "20"])]) ?? "", /four corners/);
});
