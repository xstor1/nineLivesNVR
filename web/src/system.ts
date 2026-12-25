/** Numbers and lines of the page about the computer. */

import type { Losses, Series, System } from "./api.ts";
import { size } from "./storage.ts";
import { when } from "./time.ts";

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

/** Whether the disk keeps up, in words. */
export function waiting({ since_ms, fullest, at_ms }: NonNullable<System["buffer"]>, now: number): string {
  const since = `Since the recorder started (${when(since_ms, now)})`;
  if (fullest < 0.01) return `${since} hardly anything had to wait.`;
  const most = `${since} at most ${percent(fullest)} of it was needed, ${when(at_ms, now)}.`;
  return fullest < 0.5 ? most : `${most} If it is full, video gets lost. Look what else uses this disk, or whether it is failing.`;
}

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

/** Fewer common times say nothing. */
const FEWEST = 3;
/** So rarely may chance alone put the losses of two cameras at the same times. */
const CHANCE = 0.001;

/**
 * How likely `common` or more of `all` steps are the same if two cameras lose
 * something in `a` and `b` of them and have nothing to do with each other.
 */
export function byChance(all: number, a: number, b: number, common: number): number {
  // In how many ways k can be chosen from n, as a logarithm: the numbers are large.
  const ways = (n: number, k: number): number => {
    let sum = 0;
    for (let i = 1; i <= k; i++) sum += Math.log((n - k + i) / i);
    return sum;
  };
  let sum = 0;
  for (let k = Math.max(common, a + b - all); k <= Math.min(a, b); k++) {
    sum += Math.exp(ways(a, k) + ways(all - a, b - k) - ways(all, b));
  }
  return Math.min(sum, 1);
}

/** Groups of cameras that lose packets at the same times, so probably for the same reason. */
export function sharing(cameras: Losses["cameras"]): string[][] {
  const steps = cameras.map((c) => c.lost.flatMap((n, i) => (n ? [i] : [])));
  const groups: Set<number>[] = [];
  for (let i = 0; i < cameras.length; i++) {
    for (let j = i + 1; j < cameras.length; j++) {
      const [a, b, all] = [steps[i] ?? [], steps[j] ?? [], cameras[i]?.lost.length ?? 0];
      const common = a.filter((s) => b.includes(s)).length;
      if (common < FEWEST || byChance(all, a.length, b.length, common) > CHANCE) continue;
      // Who shares with one of a group belongs to it.
      const found = groups.filter((g) => g.has(i) || g.has(j));
      for (const g of found) groups.splice(groups.indexOf(g), 1);
      groups.push(new Set([i, j, ...found.flatMap((g) => [...g])]));
    }
  }
  return groups.map((g) => [...g].toSorted((a, b) => a - b).map((i) => cameras[i]?.title ?? ""));
}

/** What to look at, for each group. */
export function advice(cameras: Losses["cameras"]): string[] {
  const list = new Intl.ListFormat("en-GB");
  return sharing(cameras).map((group) =>
    group.length > 2 && group.length > cameras.length / 2
      ? "Most cameras lose packets at the same times. Look at the network connection of this computer, and at how busy it was."
      : `${list.format(group)} lose packets at the same times. Look at what only they share: a switch, a cable or a wireless link.`,
  );
}
