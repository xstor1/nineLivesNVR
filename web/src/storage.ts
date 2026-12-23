/** How long the disk is enough. */

import type { Storage, Usage } from "./api.ts";
import { DAY, HOUR } from "./time.ts";

const GB = 1e9;

export function size(bytes: number): string {
  const gb = bytes / GB;
  if (gb >= 999.5) return `${(gb / 1000).toFixed(1)} TB`;
  if (gb >= 9.95) return `${Math.round(gb)} GB`;
  return gb >= 0.05 ? `${gb.toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
}

/** Bytes per day of recording, judged by the last one. Missing if that was less than an hour. */
export const pace = ({ day_bytes, day_ms }: Usage): number | undefined =>
  day_ms < HOUR ? undefined : (day_bytes * DAY) / day_ms;

/** Names of those that need space nobody knows. */
export const unknown = (names: string[], { cameras }: Storage): string[] =>
  names.filter((name) => !cameras.some((c) => c.name === name && pace(c) !== undefined));

/** What recordings may take in all, with what they take now. */
export function room({ cameras, max_bytes, min_free_bytes }: Storage, free: number): number {
  const used = cameras.reduce((sum, c) => sum + c.bytes, 0);
  return Math.min(max_bytes ?? Infinity, Math.max(0, used + free - min_free_bytes));
}

/**
 * Days until the oldest recordings have to make room, or Infinity if all of them
 * are deleted because of their age before that. Missing without a pace.
 */
export function days(storage: Storage, free: number): number | undefined {
  const cameras = storage.cameras
    // Those without a title were removed and need nothing new.
    .filter((c) => c.title !== null)
    .map((c) => ({ pace: pace(c) ?? 0, keep: c.keep_days ?? Infinity }))
    .filter((c) => c.pace > 0)
    .sort((a, b) => a.keep - b.keep);
  if (!cameras.length) return undefined;
  let left = room(storage, free);
  let growing = cameras.reduce((sum, c) => sum + c.pace, 0);
  let day = 0;
  // From one age limit to the next. A camera that has reached its own grows no more.
  for (const { pace, keep } of cameras) {
    const needed = growing * (keep - day);
    if (needed > left) return day + left / growing;
    left -= needed;
    growing -= pace;
    day = keep;
  }
  return Infinity;
}

export const many = (days: number): string => {
  const n = days < 10 ? Math.round(days * 2) / 2 : Math.round(days);
  if (days < 1) return "less than a day";
  return n === 1 ? "1 day" : `${n} days`;
};
