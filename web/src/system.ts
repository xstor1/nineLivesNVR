/** Numbers and lines of the page about the computer. */

import type { Series, System } from "./api.ts";
import { size } from "./storage.ts";

/** What is not known is a dash everywhere. */
const or = (value: number | null | undefined, text: (value: number) => string): string =>
  value === null || value === undefined ? "–" : text(value);

export const percent = (share: number | null | undefined): string =>
  or(share, (s) => (s > 0 && s < 0.01 ? "<1 %" : `${Math.round(s * 100)} %`));
export const bytes = (value: number | null | undefined): string => or(value, size);
const millions = (v: number): string => (v >= 5e4 && v < 1e7 ? (v / 1e6).toFixed(1) : `${Math.round(v / 1e6)}`);
export const speed = (value: number | null | undefined): string => or(value, (v) => `${millions(v)} MB/s`);
export const megabits = (value: number | null | undefined): string => or(value, (v) => `${millions(v)} Mbit/s`);
export const rate = (value: number | null | undefined): string => or(value, (v) => v.toFixed(1));
export const count = (value: number | null | undefined): string => or(value, (v) => Math.round(v).toLocaleString("en"));

/** What of the chosen pictures nobody looked at. */
export const skipped = (c: System["cameras"][number]): number | null =>
  c.watched_fps && c.dropped_fps !== null ? Math.min(1, c.dropped_fps / c.watched_fps) : null;

/** Joins what is known. */
export const facts = (...parts: (string | null | false | undefined)[]): string => parts.filter(Boolean).join(" · ");

const known = (values: Series): number[] => values.filter((v) => v !== null);
export const highest = (values: Series): number | null => (known(values).length ? Math.max(...known(values)) : null);

/** A round number above all values, for amounts without a natural limit. */
export function ceiling(values: Series, least: number): number {
  const top = Math.max(least, highest(values) ?? 0);
  const unit = 10 ** Math.floor(Math.log10(top));
  return [1, 2, 5, 10].map((n) => n * unit).find((n) => n >= top) ?? top;
}

/**
 * Lines through the middle of each part of the time, in a square of 100 by 100.
 * Where nothing was measured there is no line; a value alone is a short one.
 */
export function lines(values: Series, max: number): { line: string; area: string } {
  const x = (i: number) => ((i / values.length) * 100).toFixed(2);
  const y = (v: number) => (100 - Math.min(1, Math.max(0, v / max)) * 100).toFixed(2);
  let [line, area] = ["", ""];
  for (let i = 0; i < values.length; i++) {
    if (values[i] === null) continue;
    const first = i;
    const points: string[] = [];
    for (let v = values[i]; v !== null && v !== undefined; v = values[++i]) points.push(`${x(i + 0.5)} ${y(v)}`);
    if (points.length === 1) {
      const level = points[0]?.split(" ")[1];
      points.splice(0, 1, `${x(first)} ${level}`, `${x(first + 1)} ${level}`);
    }
    const [left, right] = [points[0]?.split(" ")[0], points.at(-1)?.split(" ")[0]];
    line += `M${points.join("L")}`;
    area += `M${left} 100L${points.join("L")}L${right} 100Z`;
  }
  return { line, area };
}
