/** Areas of a picture and how the configuration writes them. */

import type { Areas, Points } from "./api.ts";

export interface Area {
  kind: "zone" | "mask";
  name: string;
  points: Points;
  /** Seconds that somebody has to stay in a zone, or empty. */
  stay: string;
}

export const fromConfig = ({ zones, masks }: Areas): Area[] => [
  ...zones.map(({ name, area, stay_s }): Area => ({ kind: "zone", name, points: area, stay: stay_s ? String(stay_s) : "" })),
  ...masks.map((points): Area => ({ kind: "mask", name: "", points, stay: "" })),
];

/** On the picture and short. A thousandth is finer than anybody can point. */
export const place = (n: number): number => Math.round(Math.min(1, Math.max(0, n)) * 1000) / 1000;

/** Hardly anybody hits the edge of the picture exactly, but it matters: who comes close stands there. */
export const snapped = (n: number): number => (n < 0.02 ? 0 : n > 0.98 ? 1 : place(n));

const seconds = (a: Area): number => Number(a.stay.trim().replace(",", ".") || 0);

export function problem(areas: Area[]): string | undefined {
  if (areas.some((a) => a.points.length < 3)) return "Every area needs at least three corners.";
  const names = areas.filter((a) => a.kind === "zone").map((a) => a.name.trim());
  if (names.some((n) => !n)) return "Give every zone a name.";
  if (new Set(names).size < names.length) return "Two zones have the same name.";
  if (areas.some((a) => !(seconds(a) >= 0 && seconds(a) <= 3600))) return "The seconds in a zone have to be a number up to 3600.";
  return undefined;
}

/** What the server saves for the camera. */
export function forConfig(areas: Area[], onlyZones: boolean): Areas {
  const points = (list: Points): Points => list.map(([x, y]) => [place(x), place(y)]);
  const zones = areas.filter((a) => a.kind === "zone");
  return {
    // Without zones the recorder would refuse it.
    only_zones: onlyZones && zones.length > 0,
    masks: areas.filter((a) => a.kind === "mask").map((m) => points(m.points)),
    zones: zones.map((z) => ({
      name: z.name.trim(),
      area: points(z.points),
      ...(seconds(z) ? { stay_s: seconds(z) } : {}),
    })),
  };
}
