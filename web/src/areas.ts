/** Areas of a picture and how the configuration writes them. */

import type { Areas, Points } from "./api.ts";

export interface Area {
  kind: "zone" | "mask";
  name: string;
  points: Points;
}

export const fromConfig = ({ zones, masks }: Areas): Area[] => [
  ...zones.map(({ name, area }): Area => ({ kind: "zone", name, points: area })),
  ...masks.map((points): Area => ({ kind: "mask", name: "", points })),
];

/** On the picture and short. A thousandth is finer than anybody can point. */
export const place = (n: number): number => Math.round(Math.min(1, Math.max(0, n)) * 1000) / 1000;

/** Hardly anybody hits the edge of the picture exactly, but it matters: who comes close stands there. */
export const snapped = (n: number): number => (n < 0.02 ? 0 : n > 0.98 ? 1 : place(n));

export function problem(areas: Area[]): string | undefined {
  if (areas.some((a) => a.points.length < 3)) return "Every area needs at least three corners.";
  const names = areas.filter((a) => a.kind === "zone").map((a) => a.name.trim());
  if (names.some((n) => !n)) return "Give every zone a name.";
  if (new Set(names).size < names.length) return "Two zones have the same name.";
  return undefined;
}

/** Lines for `[camera.detect]`. */
export function toToml(areas: Area[], onlyZones: boolean): string {
  const points = (list: Points) =>
    `[${list.map(([x, y]) => `[${place(x).toFixed(3)}, ${place(y).toFixed(3)}]`).join(", ")}]`;
  const zones = areas.filter((a) => a.kind === "zone");
  const masks = areas.filter((a) => a.kind === "mask");
  const list = (name: string, items: string[]) =>
    items.length ? [`${name} = [`, ...items.map((i) => `  ${i},`), "]"] : [`${name} = []`];
  return [
    // Without zones the recorder would refuse it.
    `only_zones = ${onlyZones && zones.length > 0}`,
    ...list("masks", masks.map((m) => points(m.points))),
    // What JSON writes is valid in TOML, too.
    ...list("zones", zones.map((z) => `{ name = ${JSON.stringify(z.name.trim())}, area = ${points(z.points)} }`)),
  ].join("\n");
}
