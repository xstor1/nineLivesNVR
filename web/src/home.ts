/** Who is at home, and what switches home and away without anybody. */

import type { Found, Overview } from "./api.ts";
import { type ObjectName, OBJECTS } from "./events.ts";
import { clock, DAY, MINUTE, type Range } from "./time.ts";

export type By = "hand" | "week" | "phones";
export const BY: [By, string][] = [
  ["hand", "By hand"],
  ["phones", "By phones"],
  ["week", "By a plan"],
];

/** Nobody is at home then. */
export interface Span {
  /** Monday is 0. */
  days: number[];
  from: string;
  to: string;
}
export interface Phone {
  name: string;
  home: boolean;
  seen_ms: number;
  /** The one that shows this page. */
  mine: boolean;
}
export interface HomeState {
  by: By;
  week: Span[];
  timezone: string;
  phones: Phone[];
  /** Whether the device that shows this page could be added. */
  here: boolean;
  mode: Overview["mode"];
}

export const DAY_NAMES = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/** The working week, which is what most people begin with. */
export const FIRST_SPAN: Span = { days: [0, 1, 2, 3, 4], from: "08:00", to: "16:00" };

/** Whether this is an address such as 192.168.1.20. */
export function isAddress(text: string): boolean {
  const parts = text.trim().split(".");
  return parts.length === 4 && parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255);
}

/** What would not be accepted. */
export function wrongInWeek(week: Span[]): string | undefined {
  if (week.some((s) => !s.days.length)) return "Choose at least one day for each time.";
  if (week.some((s) => !s.from || !s.to)) return "Enter both times.";
  if (week.some((s) => s.from === s.to)) return "Both times are the same.";
  return undefined;
}

/** Shorter times away are not worth a summary. */
const SHORTEST = 10 * MINUTE;
/** The time without anybody at home that this person wants to hear about. `seen` is until when they have looked. */
export function alone(mode: Overview["mode"], now: number, seen: number): { range: Range; over: boolean } | undefined {
  if (!mode?.matters) return undefined;
  if (mode.away) {
    const from = Math.max(mode.left_ms || mode.since_ms, seen);
    return now - from < SHORTEST ? undefined : { range: [from, now], over: false };
  }
  if (!mode.past_ms) return undefined;
  const [from, to] = mode.past_ms;
  // Nobody wants to hear about last week.
  return to <= seen || to - from < SHORTEST || now - to > DAY ? undefined : { range: [Math.max(from, seen), to], over: true };
}

/** "people 3×, car 1×": the same person can come three times, so it is not "3 people". */
export function countText(events: Found[]): string {
  const counts = new Map<ObjectName, number>();
  for (const e of events) counts.set(e.object, (counts.get(e.object) ?? 0) + 1);
  return [...counts]
    .toSorted((a, b) => b[1] - a[1])
    .map(([o, n]) => `${OBJECTS[o][n === 1 ? 0 : 1].toLowerCase()} ${n}×`)
    .join(", ");
}

/** What a rule would have sent. */
export interface Rehearsal {
  count: number;
  /** Since when events are known, at most a week. */
  since_ms: number | null;
  cameras: [string, number][];
  latest: Found[];
}

/** More than this a day, and nobody reads them any more. */
const MANY = 20;
export function rehearsalText(
  { count, since_ms, cameras }: Rehearsal,
  when: "always" | "home" | "away",
  now: number,
  titleOf: (name: string) => string,
): { text: string; hint?: string } {
  if (since_ms === null || now - since_ms < MINUTE) return { text: "Nothing has happened yet that it could be tried on." };
  const days = (now - since_ms) / DAY;
  const time = days > 1.5 ? `the last ${Math.round(days)} days` : days > 0.9 ? "the last day" : `the time since ${clock(since_ms, false)}`;
  const only = when === "always" ? "" : when === "away" ? " if nobody had been at home" : " if somebody had always been at home";
  if (!count) return { text: `In ${time} it would have sent nothing${only}.` };
  const daily = count / Math.max(days, 1);
  const each = days > 1.5 ? `, about ${daily < 1 ? "one every few days" : `${Math.round(daily)} a day`}` : "";
  const [most] = cameras;
  const place = most && cameras.length > 1 && most[1] * 2 > count ? ` Most are from ${titleOf(most[0])}.` : "";
  return {
    text: `In ${time} it would have sent ${count} ${count === 1 ? "message" : "messages"}${each}${only}.${place}`,
    hint: daily > MANY ? "That is a lot. Choose fewer cameras, a zone or some hours, or a longer pause." : undefined,
  };
}
