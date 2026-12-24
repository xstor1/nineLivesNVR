/** Finding out when something in a part of the picture appeared or went away. */

import { type Range, SECOND } from "./time.ts";

/** What one moment looks like, small and grey. */
export interface Look {
  /** The time this picture stands for. */
  covers: Range;
  /** The chosen part, a square of `SIDE` points. */
  part: Float32Array;
  /** All around it, of the same size. */
  rest: Float32Array;
}
export interface Change<L extends Look = Look> {
  before: L;
  after: L;
  /** From 0 to 1. */
  size: number;
}

export const SIDE = 48;
const BLOCK = 8;
/** Differences of this size are noise of the camera. */
const NOISE = 60;

/**
 * How different two pictures are, from 0 to about 1. Only patterns count, in each block for itself, so that a cloud
 * before the sun is no change.
 */
export function unlike(a: Float32Array, b: Float32Array): number {
  let sum = 0;
  let weight = 0;
  for (let y = 0; y < SIDE; y += BLOCK) {
    for (let x = 0; x < SIDE; x += BLOCK) {
      let [sa, sb, saa, sbb, sab] = [0, 0, 0, 0, 0];
      for (let v = y; v < y + BLOCK; v++) {
        for (let u = x; u < x + BLOCK; u++) {
          const [p, q] = [a[v * SIDE + u] ?? 0, b[v * SIDE + u] ?? 0];
          sa += p;
          sb += q;
          saa += p * p;
          sbb += q * q;
          sab += p * q;
        }
      }
      const n = BLOCK * BLOCK;
      const [va, vb] = [Math.max(saa / n - (sa / n) ** 2, 0), Math.max(sbb / n - (sb / n) ** 2, 0)];
      const alike = (sab / n - (sa / n) * (sb / n) + NOISE) / (Math.sqrt(va * vb) + NOISE);
      // A plain wall says little about whether something stands before it.
      const w = Math.sqrt(Math.max(va, vb)) + 2;
      sum += w * (1 - alike);
      weight += w;
    }
  }
  return sum / weight;
}

/** Smaller differences are leaves, shadows and rain. */
const LEAST = 0.18;
const LASTS = 60 * SECOND;
/** So many places are looked at more closely. */
const PLACES = 6;

/** Moments spread evenly over what was recorded. */
export function spread(recorded: Range[], [from, to]: Range, count: number): number[] {
  const parts = recorded.map(([a, b]): Range => [Math.max(a, from), Math.min(b, to)]).filter(([a, b]) => b > a);
  const all = parts.reduce((sum, [a, b]) => sum + b - a, 0);
  if (!all) return [];
  const times: number[] = [];
  let [i, passed] = [0, 0];
  for (let n = 0; n < count; n++) {
    // The very end is included, but still has to be inside.
    const wanted = Math.min((all * n) / (count - 1), all - 1);
    while (i < parts.length - 1 && wanted >= passed + length(parts[i])) passed += length(parts[i++]);
    times.push(Math.floor((parts[i]?.[0] ?? from) + wanted - passed));
  }
  return times;
}
const length = (range?: Range) => (range ? range[1] - range[0] : 0);

/** Halfway between two pictures, if anything was recorded there that neither of them stands for. */
export function between(recorded: Range[], a: Look, b: Look): number | undefined {
  const [from, to] = [a.covers[1], b.covers[0]];
  if (to - from < SECOND) return undefined;
  return spread(recorded, [from, to], 3)[1];
}

const middle = (values: number[]) => values.toSorted((a, b) => a - b)[Math.floor(values.length / 2)] ?? 0;

/**
 * Looks at `count` moments and then closer and closer at those where the picture changed for good. Somebody who only
 * walks by is no change. `look` gives nothing where there is no picture; several are asked for at the same time.
 */
export async function findChanges<L extends Look>(
  look: (ms: number) => Promise<L | undefined>,
  recorded: Range[],
  range: Range,
  count = 32,
  onfound: (soFar: Change<L>[]) => void = () => {},
): Promise<Change<L>[]> {
  const looks: L[] = [];
  for (const l of await Promise.all(spread(recorded, range, count).map(look))) {
    if (l && l.covers[0] !== looks.at(-1)?.covers[0]) looks.push(l);
  }
  const apart = (a: L | undefined, b: L | undefined) => (a && b ? unlike(a.part, b.part) : 1);
  /** Both before are unlike both after. */
  const sizes = looks.slice(1).map((_, i) =>
    Math.min(
      apart(looks[i], looks[i + 1]),
      apart(looks[i - 1], looks[i + 1]),
      apart(looks[i], looks[i + 2]),
      apart(looks[i - 1], looks[i + 2]),
    ),
  );
  // Where trees move all the time, only more than that counts.
  const least = Math.max(LEAST, 2 * middle(looks.slice(1).map((l, i) => apart(looks[i], l))));
  const places = sizes
    .map((size, i) => ({ size, i }))
    .filter(({ size }) => size > least)
    .toSorted((a, b) => b.size - a.size)
    .slice(0, PLACES);
  const found: Change<L>[] = [];
  await Promise.all(
    places.map(async ({ i, size }) => {
      const [first, last] = [looks[i], looks[i + 1]];
      if (!first || !last) return;
      let [before, after] = [first, last];
      for (let ms = between(recorded, before, after); ms !== undefined; ms = between(recorded, before, after)) {
        const half = await look(ms);
        if (!half || half.covers[0] <= before.covers[0] || half.covers[0] >= after.covers[0]) break;
        if (unlike(half.part, first.part) < unlike(half.part, last.part)) before = half;
        else after = half;
      }
      // When the light changes, everything does.
      if (size < 1.3 * unlike(before.rest, after.rest)) return;
      // It has to last. Somebody who stood there just then is gone a minute later.
      const [earlier, later] = await Promise.all([look(before.covers[0] - LASTS), look(after.covers[1] + LASTS)]);
      const pairs: [L, L][] = [[earlier ?? before, later ?? after], [earlier ?? before, after], [before, later ?? after]];
      if (pairs.some(([a, b]) => unlike(a.part, b.part) < least)) return;
      found.push({ before, after, size });
      found.sort((a, b) => a.after.covers[0] - b.after.covers[0]);
      onfound([...found]);
    }),
  );
  return found;
}
