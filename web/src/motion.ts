/** Looking for motion in a part of the picture. */

import { LEAD } from "./events.ts";
import { DAY, moment, type Range, SECOND } from "./time.ts";

/** From 0 to 1, measured from the left top corner of the picture. */
export interface Part {
  x: number;
  y: number;
  w: number;
  h: number;
}
export type Place = [x: number, y: number];

/** How far the buttons for the next and previous motion look. */
export const REACH = 7 * DAY;
/** A finger that only taps means what is around it. */
const TAP = 0.1;

const hold = (v: number) => Math.min(Math.max(v, 0), 1);

/** What lies between two corners, or around the first one if they are almost the same. */
export function partBetween([ax, ay]: Place, [bx, by]: Place): Part {
  const tapped = Math.abs(ax - bx) < 0.02 && Math.abs(ay - by) < 0.02;
  const [from, to] = tapped
    ? [[ax - TAP / 2, ay - TAP / 2], [ax + TAP / 2, ay + TAP / 2]]
    : [[Math.min(ax, bx), Math.min(ay, by)], [Math.max(ax, bx), Math.max(ay, by)]];
  const [x, y] = [hold(from[0] ?? 0), hold(from[1] ?? 0)];
  return { x, y, w: hold(to[0] ?? 0) - x, h: hold(to[1] ?? 0) - y };
}

/** Playback begins a little before the motion, so what is being played is not the next one. */
const NEAR = 5 * SECOND;

/** Where to look for the next or previous one, seen from the moment on the screen. */
export const reach = (at: number, direction: 1 | -1, now: number): Range =>
  direction > 0 ? [at + LEAD + NEAR, Math.min(at + REACH, now)] : [Math.max(at - REACH, 0), at + LEAD];

/** The next motion, or the previous one. During a long one, back leads to its beginning first. */
export function nextMotion(ranges: Range[], at: number, direction: 1 | -1): number | undefined {
  const starts = ranges.map(([from]) => from);
  return direction > 0
    ? starts.find((from) => from > at + LEAD + NEAR)
    : starts.findLast((from) => from < at + LEAD - NEAR);
}

/** What was found on the time bar. `since` says how far back anything is known. */
export function motionText(ranges: Range[], [from, to]: Range, since: number | null, now: number): string {
  if (since === null) return "No motion was remembered yet.";
  const count = ranges.filter(([a, b]) => b > from && a < to).length;
  const found = count === 0 ? "None" : count === 1 ? "Once" : `${count} times`;
  return `${found} on the time bar${since > from ? `, known since ${moment(since, now)}` : ""}`;
}
