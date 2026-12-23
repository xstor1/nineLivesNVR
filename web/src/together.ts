/** Playing several cameras as if they were one recording. */

import type { Camera } from "./api.ts";
import type { Range } from "./time.ts";

/** Each is a whole recording, and browsers decode only so many. */
export const MOST = 4;

export const togetherLink = (cameras: string[], ms: number): string =>
  `#together/${Math.floor(ms)}?${cameras.map((c) => `camera=${encodeURIComponent(c)}`).join("&")}`;

/** This camera and others that belong to it. */
export function beside(all: Camera[], camera: Camera): string[] {
  const same = all.filter((c) => c !== camera && c.groups.some((g) => camera.groups.includes(g)));
  return [camera, ...same].slice(0, MOST).map((c) => c.name);
}

/** What one player has to do to stay with the clock: jump, wait for it, or play so many times faster. */
export type Steering = "seek" | "wait" | number;

/** `ahead` in seconds of the recording. Fast playback covers more of them before anybody can react. */
export function steer(ahead: number, speed: number): Steering {
  const by = ahead / Math.max(speed, 1);
  if (by > 10 || by < -1.5) return "seek";
  if (by > 0.25) return "wait";
  return by > 0.06 ? 0.95 : by < -0.06 ? 1.1 : 1;
}

/** Short enough for a player to leave out without anybody noticing. */
const SHORT = 3000;

/** Times in which at least one of them was recorded. */
export function united(all: Range[][]): Range[] {
  const joined: Range[] = [];
  for (const [from, to] of all.flat().toSorted((a, b) => a[0] - b[0])) {
    const last = joined.at(-1);
    if (last && from - last[1] <= SHORT) last[1] = Math.max(last[1], to);
    else joined.push([from, to]);
  }
  return joined;
}

export const playsAt = (ranges: Range[], ms: number): boolean => united([ranges]).some(([a, b]) => a <= ms && ms < b);

/** Moves the clock on. Where nobody recorded anything it goes to the next recording, `undefined` if there is none. */
export function advance(ranges: Range[], ms: number, by: number): number | undefined {
  const next = ranges.find(([, to]) => to > ms + by);
  return next && Math.max(next[0], ms + by);
}
