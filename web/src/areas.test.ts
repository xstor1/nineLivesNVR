import assert from "node:assert/strict";
import { test } from "node:test";
import type { Points } from "./api.ts";
import { type Area, around, changes, doubt, forConfig, fromConfig, isAside, isRoad, type Part, place, problem, removeCorner, snapped, newScale, scaleDoubt } from "./areas.ts";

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
  assert.match(problem([measured(road, ["6", ""])]) ?? "", /how long both/);
  assert.match(problem([measured(road, ["6", "x"])]) ?? "", /how long both/);
  assert.match(problem([measured(road, ["6", "2000"])]) ?? "", /from 1 to 1000/);
  assert.match(problem([measured(road.slice(0, 3), ["6", "20"])]) ?? "", /four corners/);
  const [a, b, c, d] = road as [[number, number], [number, number], [number, number], [number, number]];
  // Crossed, and with a corner that goes inwards.
  assert.match(problem([measured([a, c, b, d], ["6", "20"])]) ?? "", /four corners/);
  assert.match(problem([measured([a, b, [0.5, 0.4], d], ["6", "20"])]) ?? "", /four corners/);
});

test("a scale measures a zone of any shape", () => {
  const seen = (x: number, y: number): [number, number] => {
    const far = y * Math.cos(0.3) + 4 * Math.sin(0.3);
    return [0.5 + (0.8 * x) / far, 0.5 + (1.4 * (4 * Math.cos(0.3) - y * Math.sin(0.3))) / far];
  };
  const box = (x: number, y: number, wide: number, long: number): Points => [seen(x, y), seen(x + wide, y), seen(x + wide, y + long), seen(x, y + long)];
  const shape: Points = [seen(-3, 8), seen(0, 7), seen(3, 9), seen(3, 20), seen(-3, 18)];
  const area: Area = { ...zone("drive"), points: shape, scale: box(-1, 9, 2.5, 5), sides: ["2,5", "5"] };
  assert.equal(problem([area]), undefined);
  const [saved] = forConfig([area], false).zones;
  assert.deepEqual([saved?.size_m, saved?.scale?.length, saved?.area.length], [[2.5, 5], 4, 5]);
  assert.deepEqual(forConfig(fromConfig(forConfig([area], false)), false), forConfig([area], false));
  assert.match(problem([{ ...area, sides: ["", ""] }]) ?? "", /how long both/);
  const [a, b, c, d] = area.scale as [[number, number], [number, number], [number, number], [number, number]];
  assert.match(problem([{ ...area, scale: [a, c, b, d] }]) ?? "", /scale/);
  // The zone can be changed without measuring again.
  const changed = { ...area, points: [...shape] };
  removeCorner(changed, 0);
  assert.deepEqual([changed.sides, changed.scale], [area.sides, area.scale]);

  const all = scaleDoubt(area);
  assert.ok(all > 0 && all < 0.5, String(all));
  assert.ok(scaleDoubt({ ...area, scale: box(-1, 9, 1, 1), sides: ["1", "1"] }) > 2 * all, "a small one says less");
  assert.ok(scaleDoubt({ ...area, scale: box(-3, 8, 6, 11), sides: ["6", "11"] }) < all / 2);
  assert.equal(scaleDoubt({ ...area, points: [...shape, [0.5, 0]] }), Infinity, "there is only sky");
  assert.equal(scaleDoubt({ ...area, sides: ["", ""] }), 0);
  assert.ok(isRoad(newScale(shape)));
  assert.ok(isRoad(newScale([[0, 0], [0.01, 0], [0, 0.01]])), "in a corner of the picture");
});

test("lengths of pieces never turn into lengths of whole sides", () => {
  const points: Points = [[0.2, 0.8], [0.8, 0.8], [0.6, 0.2], [0.4, 0.2]];
  const road = (): Area => ({ ...zone("road"), points: [...points], sides: ["1", "2"], parts: [[0.1, 0.3], [0, 0.2]] });
  const saved = (area: Area) => forConfig([area], false).zones[0]?.size_m;
  const before = saved(road());
  assert.ok(before);
  // One corner too many, and it is taken away again.
  const area = road();
  area.points.push([0.1, 0.5]);
  removeCorner(area, 4);
  assert.deepEqual(saved(area), before);
  // Without one of the others the sides are not those that were measured.
  removeCorner(area, 1);
  assert.deepEqual([area.sides, area.parts], [["", ""], undefined]);
});

test("a measured part of a side tells how long the whole side is", () => {
  // A camera 4 m above the road that looks down a little and turned by 0.3, and a rectangle of 5 x 16 m before it.
  const [down, turned] = [0.3, 0.3];
  const seen = (x: number, y: number): [number, number] => {
    const [right, ahead] = [x * Math.cos(turned) - y * Math.sin(turned), x * Math.sin(turned) + y * Math.cos(turned)];
    const far = ahead * Math.cos(down) + 4 * Math.sin(down);
    return [0.5 + (0.8 * right) / far, 0.5 + (1.4 * (4 * Math.cos(down) - ahead * Math.sin(down))) / far];
  };
  const [x, y] = [-1, 8];
  const road: Points = [seen(x, y), seen(x + 5, y), seen(x + 5, y + 16), seen(x, y + 16)];
  assert.ok(isRoad(road));
  const between = ([a, b]: [number, number], [c, d]: [number, number], [e, f]: [number, number]) => Math.hypot(e - a, f - b) / Math.hypot(c - a, d - b);
  const [first, second, third] = road as [[number, number], [number, number], [number, number]];
  const parts: [Part, Part] = [
    [between(first, second, seen(x + 1, y)), between(first, second, seen(x + 2, y))],
    // Entered from the far end to the near one.
    [between(second, third, seen(x + 5, y + 4)), between(second, third, seen(x + 5, y + 2))],
  ];
  const area = { ...zone("road"), points: road, sides: ["1", "2"] as [string, string], parts };
  assert.equal(problem([area]), undefined);
  assert.deepEqual(forConfig([area], false).zones[0]?.size_m, [5, 16]);
  // In the picture these 2 of 16 metres take up half as much again, because they are close.
  assert.ok(Math.abs(parts[1][0] - parts[1][1]) > 1.5 * (2 / 16));
  // A shorter piece, or one further away, is less certain.
  const far: Part = [between(second, third, seen(x + 5, y + 12)), between(second, third, seen(x + 5, y + 14))];
  assert.ok(doubt(road, 1, far) > 2 * doubt(road, 1, parts[1]));
  assert.ok(doubt(road, 1, [0, 1]) < 0.02);
  assert.match(problem([{ ...area, parts: [[0.5, 0.5], parts[1]] }]) ?? "", /from 1 to 1000/);
});
