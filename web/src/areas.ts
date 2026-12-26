/** Areas of a picture and how the configuration writes them. */

import type { Areas, Found, Ignored, Mistake, Points } from "./api.ts";
import { OBJECTS, type ObjectName } from "./events.ts";

export interface Area {
  kind: "zone" | "mask";
  name: string;
  points: Points;
  /** Seconds that somebody has to stay in a zone, or empty. */
  stay: string;
  /** Metres between the first corner and the second, and on to the third. Both empty: no speed. */
  sides: [string, string];
  /** The metres are for these parts of the two sides, from 0 to 1 in the picture. Missing: for the whole sides. */
  parts?: [Part, Part];
  /** Another rectangle on the ground that the metres are for. Then the zone can have any shape. */
  scale?: Points;
  /** What is ignored here. Everything if there are none. */
  objects: ObjectName[];
}

export type Part = [from: number, to: number];

export const fromConfig = ({ zones, masks, ignore }: Areas): Area[] => [
  ...zones.map(({ name, area, stay_s, size_m, scale }): Area => ({
    kind: "zone",
    name,
    points: area,
    stay: stay_s ? String(stay_s) : "",
    sides: size_m ? [String(size_m[0]), String(size_m[1])] : ["", ""],
    ...(scale ? { scale } : {}),
    objects: [],
  })),
  ...masks.map((points): Area => ({ kind: "mask", name: "", points, stay: "", sides: ["", ""], objects: [] })),
  ...ignore.map(({ objects, area }): Area => ({ kind: "mask", name: "", points: area, stay: "", sides: ["", ""], objects })),
];

/** On the picture and short. A thousandth is finer than anybody can point. */
export const place = (n: number): number => Math.round(Math.min(1, Math.max(0, n)) * 1000) / 1000;

/** Hardly anybody hits the edge of the picture exactly, but it matters: who comes close stands there. */
export const snapped = (n: number): number => (n < 0.02 ? 0 : n > 0.98 ? 1 : place(n));

const number = (text: string): number => Number(text.trim().replace(",", ".") || 0);
const seconds = (a: Area): number => number(a.stay);
/** How much further away the end of a side is than its beginning. Four corners of a rectangle on the ground tell that. */
function further(points: Points, side: 0 | 1): number {
  const [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = points as [[number, number], [number, number], [number, number], [number, number]];
  const [dx1, dx2, sx] = [x1 - x2, x3 - x2, x0 - x1 + x2 - x3];
  const [dy1, dy2, sy] = [y1 - y2, y3 - y2, y0 - y1 + y2 - y3];
  const all = dx1 * dy2 - dx2 * dy1;
  const [g, h] = [(sx * dy2 - dx2 * sy) / all, (dx1 * sy - sx * dy1) / all];
  return side === 0 ? 1 + g : (1 + g + h) / (1 + g);
}
/** Which share of the side on the ground a part of it in the picture is. What is further away looks smaller. */
export function shareOf(points: Points, side: 0 | 1, [from, to]: Part): number {
  const by = further(points, side);
  const ground = (t: number) => t / (by * (1 - t) + t);
  return Math.abs(ground(to) - ground(from));
}
/** How wrong the length usually gets, if each end is marked wrongly by 0.0015 of the picture. Nobody points better. */
export function doubt(points: Points, side: 0 | 1, part: Part): number {
  const [a, b] = [points[side], points[side + 1]];
  if (!a || !b) return 1;
  const step = 0.0015 / Math.max(Math.hypot(b[0] - a[0], b[1] - a[1]), 0.001);
  const share = shareOf(points, side, part);
  const moved = [[part[0] + step, part[1]], [part[0], part[1] + step]].map((p) => shareOf(points, side, p as Part) - share);
  return share > 0 ? Math.hypot(...moved) / share : 1;
}
/** The whole side in metres, to the centimetre. */
export function lengthOf(a: Area, side: 0 | 1): number {
  const metres = number(a.sides[side]);
  if (a.scale || !a.parts || !isRoad(a.points)) return metres;
  return Math.round((metres / shareOf(a.points, side, a.parts[side])) * 100) / 100;
}
const measures = (a: Area): boolean => a.kind === "zone" && (Boolean(a.scale) || a.sides.some((s) => s.trim() !== ""));

/** Finer than corners: what is measured is often small in the picture. */
export const finely = (n: number): number => Math.round(Math.min(1, Math.max(0, n)) * 10_000) / 10_000;

/** Something to begin with: in the middle of the zone, smaller at the far end as things on the ground are. */
export function newScale(points: Points): Points {
  const [xs, ys] = [points.map((p) => p[0]), points.map((p) => p[1])];
  const [left, right, top, bottom] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const [x, y] = [(left + right) / 2, (top + bottom) / 2];
  const [wide, high] = [Math.max((right - left) / 6, 0.05), Math.max((bottom - top) / 6, 0.05)];
  const corners: Points = [[x - wide * 0.8, y - high], [x + wide * 0.8, y - high], [x + wide, y + high], [x - wide, y + high]];
  return corners.map(([a, b]) => [finely(a), finely(b)]);
}

type Place = [number, number];
type Map = (at: Place) => Place | undefined;
/** From the ground to the picture and back, by a rectangle of which the picture shows the corners. Nothing beyond the horizon. */
function ground(corners: Points, [wide, long]: Place): { seen: Map; from: Map } {
  const [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = corners as [Place, Place, Place, Place];
  const [dx1, dx2, sx] = [x1 - x2, x3 - x2, x0 - x1 + x2 - x3];
  const [dy1, dy2, sy] = [y1 - y2, y3 - y2, y0 - y1 + y2 - y3];
  const all = dx1 * dy2 - dx2 * dy1;
  const [g, h] = [(sx * dy2 - dx2 * sy) / all, (dx1 * sy - sx * dy1) / all];
  const [a, b, d, e] = [x1 - x0 + g * x1, x3 - x0 + h * x3, y1 - y0 + g * y1, y3 - y0 + h * y3];
  const side = Math.sign(a * e - b * d + (d * h - e * g) * x0 + (b * g - a * h) * y0);
  return {
    seen: ([u, v]) => {
      const w = (g * u) / wide + (h * v) / long + 1;
      return w > 0 ? [((a * u) / wide + (b * v) / long + x0) / w, ((d * u) / wide + (e * v) / long + y0) / w] : undefined;
    },
    from: ([x, y]) => {
      const w = (d * h - e * g) * x + (b * g - a * h) * y + a * e - b * d;
      if (!(w * side > 0)) return undefined;
      return [(((e - y0 * h) * x + (x0 * h - b) * y + b * y0 - x0 * e) / w) * wide, (((y0 * g - d) * x + (a - x0 * g) * y + x0 * d - a * y0) / w) * long];
    },
  };
}

/** How wrong a speed gets where the scale fits worst in the zone, if each of its corners is marked wrongly by 0.0015 of
 * the picture. More than 1 if the zone reaches to the horizon. */
export function scaleDoubt({ points, scale, sides }: Area): number {
  const size: Place = [number(sides[0]), number(sides[1])];
  if (!scale || !isRoad(scale) || !(size[0] > 0 && size[1] > 0)) return 0;
  const right = ground(scale, size);
  const beside = scale.flatMap((_, i) =>
    [0, 1].map((axis) => ground(scale.map((p, k): Place => (k === i ? [p[0] + (axis ? 0 : 0.0015), p[1] + (axis ? 0.0015 : 0)] : p)), size)),
  );
  let worst = 0;
  for (const corner of points) {
    const at = right.from(corner);
    if (!at) return Infinity;
    for (const step of [[0.5, 0], [0, 0.5]] as Place[]) {
      const [a, b] = [right.seen([at[0] - step[0], at[1] - step[1]]), right.seen([at[0] + step[0], at[1] + step[1]])];
      if (!a || !b) return Infinity;
      const off = beside.map((other) => {
        const [c, d] = [other.from(a), other.from(b)];
        return c && d ? Math.hypot(d[0] - c[0], d[1] - c[1]) - 1 : Infinity;
      });
      worst = Math.max(worst, Math.hypot(...off));
    }
  }
  return worst;
}

/** Four corners of which none goes inwards. That is how a rectangle on the ground looks from everywhere. */
export function isRoad(points: Points): boolean {
  if (points.length !== 4) return false;
  const turns = points.map((a, i) => {
    const [b, c] = [points[(i + 1) % 4] ?? a, points[(i + 2) % 4] ?? a];
    return (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
  });
  return turns.every((t) => t > 1e-5) || turns.every((t) => t < -1e-5);
}

/** Takes a corner away, and what was measured if that no longer fits. */
export function removeCorner(area: Area, index: number): void {
  area.points.splice(index, 1);
  // It is measured somewhere else.
  if (area.scale) return;
  // The next corner comes last. So the numbers would stand for other sides than those measured,
  // unless it was the last one: then the first corners stay what they were.
  if (index >= area.points.length) return;
  area.sides = ["", ""];
  area.parts = undefined;
}

export function problem(areas: Area[]): string | undefined {
  if (areas.some((a) => a.points.length < 3)) return "Every area needs at least three corners.";
  const names = areas.filter((a) => a.kind === "zone").map((a) => a.name.trim());
  if (names.some((n) => !n)) return "Give every zone a name.";
  if (new Set(names).size < names.length) return "Two zones have the same name.";
  if (areas.some((a) => !(seconds(a) >= 0 && seconds(a) <= 3600))) return "The seconds in a zone have to be a number up to 3600.";
  const roads = areas.filter(measures);
  if (roads.some((a) => a.scale && !isRoad(a.scale))) return "The scale has to look like a rectangle on the ground. Its sides must not cross.";
  if (roads.some((a) => !a.scale && !isRoad(a.points))) return "To measure speed, a zone needs exactly four corners, a rectangle on the road, or a scale.";
  if (roads.some((a) => a.sides.some((s) => !(number(s) > 0)))) return "Enter how long both are, in metres.";
  if (roads.some((a) => ([0, 1] as const).some((i) => !(lengthOf(a, i) >= 1 && lengthOf(a, i) <= 1000)))) return "Both sides of the road have to be from 1 to 1000 metres long.";
  return undefined;
}

/** What the server saves for the camera. */
export function forConfig(areas: Area[], onlyZones: boolean): Areas {
  const points = (list: Points): Points => list.map(([x, y]) => [place(x), place(y)]);
  const zones = areas.filter((a) => a.kind === "zone");
  return {
    // Without zones the recorder would refuse it.
    only_zones: onlyZones && zones.length > 0,
    masks: areas.filter((a) => a.kind === "mask" && !a.objects.length).map((m) => points(m.points)),
    ignore: areas
      .filter((a) => a.kind === "mask" && a.objects.length)
      .map(({ objects, points: area }) => ({ objects: [...objects], area: points(area) })),
    zones: zones.map((z) => ({
      name: z.name.trim(),
      area: points(z.points),
      ...(seconds(z) ? { stay_s: seconds(z) } : {}),
      ...(measures(z) ? { size_m: [lengthOf(z, 0), lengthOf(z, 1)] as [number, number] } : {}),
      ...(z.scale ? { scale: z.scale.map(([x, y]): [number, number] => [finely(x), finely(y)]) } : {}),
    })),
  };
}

/** Only what differs, because somebody may have changed the rest in the meantime. */
export function changes(before: Areas, now: Areas): Partial<Areas> {
  const same = (key: string) => JSON.stringify(before[key as keyof Areas]) === JSON.stringify(now[key as keyof Areas]);
  return Object.fromEntries(Object.entries(now).filter(([key]) => !same(key)));
}

/** For a model a van is a car in one picture and a truck in the next one. */
const LARGE: ObjectName[] = ["car", "truck", "bus"];
/** What to call it, in the middle of a sentence. */
const called = (object: ObjectName): string => (LARGE.includes(object) ? "car or truck" : OBJECTS[object][0].toLowerCase());
export const never = (object: ObjectName): string => `Never a ${called(object)} here`;

/** Around where the object of an event stood, for what it was taken for by mistake. */
export function around({ object, area: { x, y, w, h } }: Pick<Found, "object"> & { area: NonNullable<Found["area"]> }, looked: readonly ObjectName[]): Ignored {
  const [middle, foot] = [x + w / 2, y + h];
  const [wide, high] = [Math.max(w / 4, 0.02), Math.max(h / 6, 0.02)];
  const [left, top, right, bottom] = [middle - wide, foot - high, middle + wide, foot + high].map(place) as [number, number, number, number];
  const same = LARGE.includes(object) ? LARGE.filter((o) => o === object || looked.includes(o)) : [object];
  return { objects: same, area: [[left, top], [right, top], [right, bottom], [left, bottom]] };
}

/** One that was put aside comes back only if it goes on. */
export const isAside = ({ camera, object, last_ms }: Mistake, aside: Record<string, number>, week = 7 * 86_400_000): boolean =>
  last_ms < (aside[`${camera}/${object}`] ?? 0) + week;
