import assert from "node:assert/strict";
import { test } from "node:test";
import { type Change, findChanges, type Look, SIDE, spread, unlike } from "./changes.ts";
import type { Range } from "./time.ts";

const HOUR = 3_600_000;
const FILE = 10_000;

let seed = 1;
const noise = () => (((seed = (seed * 48271) % 2147483647) / 2147483647) - 0.5) * 8;

/** A street with a pattern, maybe with a car on it, in some light. */
function picture({ car = false, person = false, light = 1, dark = 0, night = false } = {}): Float32Array {
  const points = new Float32Array(SIDE * SIDE);
  for (let y = 0; y < SIDE; y++) {
    for (let x = 0; x < SIDE; x++) {
      let v = 110 + 25 * Math.sin(x / 3) + 15 * Math.cos(y / 5);
      if (night) v = 60 + 30 * Math.cos(x / 2 + y / 4);
      if (car && x > 10 && x < 34 && y > 14 && y < 34) v = (x + y) % 9 < 4 ? 30 : 190;
      if (person && x > 20 && x < 30 && y > 5 && y < 44) v = y % 7 < 3 ? 20 : 80;
      points[y * SIDE + x] = v * light - dark + noise();
    }
  }
  return points;
}

/** A camera for a day. `scene` tells what is seen when. */
function camera(scene: (ms: number) => Parameters<typeof picture>[0] & { all?: boolean }) {
  let asked = 0;
  const look = async (ms: number): Promise<Look> => {
    asked++;
    const start = Math.floor(ms / FILE) * FILE;
    const { all, ...what } = scene(start);
    return { covers: [start, start + FILE], part: picture(what), rest: picture(all ? what : { light: what.light, dark: what.dark }) };
  };
  return { look, asked: () => asked };
}
const DAY: Range[] = [[0, 24 * HOUR]];
const times = (found: Change[]) => found.map((c) => c.after.covers[0]);

test("light does not matter, a car does", () => {
  assert.ok(unlike(picture(), picture()) < 0.1);
  assert.ok(unlike(picture(), picture({ light: 0.6, dark: 10 })) < 0.15, "a cloud");
  assert.ok(unlike(picture(), picture({ car: true })) > 0.3);
});

test("the moment a car went away is found in a day with few pictures", async () => {
  const gone = 14 * HOUR + 123_456;
  const { look, asked } = camera((ms) => ({ car: ms < gone, light: 0.5 + 0.5 * Math.sin((ms / HOUR / 24) * Math.PI) }));
  const found = await findChanges(look, DAY, [0, 24 * HOUR]);
  assert.deepEqual(times(found), [Math.ceil(gone / FILE) * FILE]);
  assert.equal(found[0]?.before.covers[1], found[0]?.after.covers[0], "nothing lies between them");
  assert.ok(asked() < 50, `${asked()} of 8640`);
});

test("each coming and going is found, and nobody who walks by", async () => {
  const inside = (ms: number) => ms >= 5 * HOUR && ms < 11 * HOUR;
  // Somebody stands there in every seventh picture.
  const { look } = camera((ms) => ({ car: inside(ms), person: Math.floor(ms / FILE) % 7 === 0 }));
  const found = await findChanges(look, DAY, [0, 24 * HOUR]);
  const near = (ms: number) => times(found).some((t) => Math.abs(t - ms) <= 3 * FILE);
  assert.ok(near(5 * HOUR) && near(11 * HOUR), String(times(found)));
  assert.equal(found.length, 2);
});

test("nothing is reported if nothing changed, or only the light of everything", async () => {
  assert.deepEqual(await findChanges(camera(() => ({})).look, DAY, [0, 24 * HOUR]), []);
  const { look } = camera((ms) => ({ night: ms > 17 * HOUR, all: true }));
  assert.deepEqual(await findChanges(look, DAY, [0, 24 * HOUR]), []);
});

test("times without a recording are passed over", async () => {
  const recorded: Range[] = [[0, HOUR], [20 * HOUR, 24 * HOUR]];
  assert.deepEqual(spread(recorded, [0, 24 * HOUR], 6), [0, 20 * HOUR, 21 * HOUR, 22 * HOUR, 23 * HOUR, 24 * HOUR - 1]);
  assert.deepEqual(spread([], [0, HOUR], 6), []);
  // It went while nothing was recorded.
  const { look } = camera((ms) => ({ car: ms < 10 * HOUR }));
  const [found] = await findChanges(look, recorded, [0, 24 * HOUR]);
  assert.deepEqual([found?.before.covers[1], found?.after.covers[0]], [HOUR, 20 * HOUR]);
  const nothing = async () => undefined;
  assert.deepEqual(await findChanges(nothing, recorded, [0, 24 * HOUR]), []);
});
