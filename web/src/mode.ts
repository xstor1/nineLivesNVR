/** Whether people are at home, and until when messages rest. */

import type { Overview } from "./api.ts";
import { clock, DAY, HOUR, moment, startOfDay } from "./time.ts";

export type Mode = NonNullable<Overview["mode"]>;

const MORNING = 7;
/** The next seven o'clock. */
export function morning(now: number): number {
  const of = (day: number) => new Date(day).setHours(MORNING);
  const today = of(startOfDay(now));
  return today > now ? today : of(startOfDay(now, 1));
}

/** When the pause ends, if there is one. */
export const pausedUntil = (mode: Mode, now: number): number | undefined =>
  mode.quiet_until_ms !== null && mode.quiet_until_ms > now ? mode.quiet_until_ms : undefined;

/** In the menu, where there is little room. */
export function modeName(mode: Mode, now: number): string {
  if (pausedUntil(mode, now)) return "Paused";
  return mode.away ? "Away" : "At home";
}

/** What it means for messages right now. */
export function modeText(mode: Mode, now: number): string {
  const end = pausedUntil(mode, now);
  if (end === undefined) {
    const since = mode.away && mode.left_ms ? `Nobody is at home since ${moment(mode.left_ms, now)}. ` : "";
    return since + (mode.matters ? "Messages are sent as they are set up." : "No message depends on it yet. One can be set up to come only when away.");
  }
  const tomorrow = startOfDay(end) !== startOfDay(now) ? " tomorrow" : "";
  return `No messages about events until ${clock(end, false)}${tomorrow}. Failures are still told.`;
}

/** The server takes no longer pause than a day. */
export const PAUSES: [string, (now: number) => number][] = [
  ["1 hour", (now) => now + HOUR],
  ["Until morning", morning],
  ["1 day", (now) => now + DAY],
];
