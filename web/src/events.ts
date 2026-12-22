/** What the list of events needs and no browser is involved in. */

import type { Found, Overview } from "./api.ts";
import { dayName, MINUTE, moment, SECOND, startOfDay } from "./time.ts";

export const OBJECTS = {
  person: ["Person", "People"],
  car: ["Car", "Cars"],
  bicycle: ["Bicycle", "Bicycles"],
  motorcycle: ["Motorcycle", "Motorcycles"],
  dog: ["Dog", "Dogs"],
  cat: ["Cat", "Cats"],
} as const;
export type ObjectName = keyof typeof OBJECTS;

/** The other opinion is doubt, not proof. */
export const isDoubtful = (e: Found): boolean => e.description?.confirmed === false;

export const nameOf = (e: Found): string => OBJECTS[e.object][0] + (isDoubtful(e) ? "?" : "");

/** Playback starts a little earlier, to see where the object came from. */
export const LEAD = 3 * SECOND;

export interface Choice {
  objects: ObjectName[];
  camera?: string;
  zone?: string;
  /** Any time of the day to show. */
  day?: number;
  /** What should be in the picture. */
  text?: string;
  /** Without events the language model doubts. */
  sure?: boolean;
}

const isObject = (name: string): name is ObjectName => Object.hasOwn(OBJECTS, name);

/** The choice is a part of the address, so that it can be bookmarked and "back" returns to it. */
export function parseChoice(address: string): Choice {
  const values = new URLSearchParams(address);
  const [year, month, day] = (values.get("day") ?? "").split("-").map(Number);
  const date = year && month && day ? new Date(year, month - 1, day).getTime() : undefined;
  return {
    objects: (values.get("object") ?? "").split(",").filter(isObject),
    camera: values.get("camera") || undefined,
    zone: values.get("zone") || undefined,
    day: date && Number.isFinite(date) ? date : undefined,
    text: values.get("text")?.trim() || undefined,
    sure: values.has("sure") || undefined,
  };
}

/** `2026-12-24`, as fields for dates write it. */
export function dateText(ms: number): string {
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${String(d.getFullYear()).padStart(4, "0")}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

export function choiceAddress({ objects, camera, zone, day, text: question, sure }: Choice): string {
  const values = new URLSearchParams();
  if (question) values.set("text", question);
  if (objects.length) values.set("object", objects.join(","));
  if (camera) values.set("camera", camera);
  if (zone) values.set("zone", zone);
  if (day !== undefined) values.set("day", dateText(day));
  if (sure) values.set("sure", "1");
  const text = values.toString().replaceAll("%2C", ",");
  return text && `?${text}`;
}

/** The same choice as the server understands it. */
export function choiceQuery(choice: Choice): string {
  const values = new URLSearchParams(choiceAddress({ ...choice, day: undefined, sure: undefined }));
  if (choice.day !== undefined) {
    values.set("from", String(startOfDay(choice.day)));
    values.set("to", String(startOfDay(choice.day, 1)));
  }
  if (choice.sure) values.set("hide_doubtful", "true");
  return values.toString();
}

/** Newest first, each once, in its latest state. */
export function merge(known: Found[], news: Found[]): Found[] {
  const all = new Map([...known, ...news].map((e) => [e.id, e]));
  return [...all.values()].sort((a, b) => b.start_ms - a.start_ms || b.id - a.id);
}

/** Brings what is shown up to date and keeps newer events apart, so that nothing moves under a finger. */
export function update(shown: Found[], page: Found[]): { shown: Found[]; waiting: Found[] } {
  const first = shown[0];
  if (!first) return { shown: page, waiting: [] };
  const known = new Set(shown.map((e) => e.id));
  // An event begins a little before it is found, so it may belong between the known ones.
  const waiting = page.filter((e) => !known.has(e.id) && e.start_ms > (shown.at(-1)?.start_ms ?? 0));
  return { shown: merge(shown, page.filter((e) => known.has(e.id))), waiting };
}

export interface Day {
  start: number;
  title: string;
  events: Found[];
}

export function byDay(events: Found[], now: number): Day[] {
  const days: Day[] = [];
  for (const e of events) {
    const start = startOfDay(e.start_ms);
    if (days.at(-1)?.start !== start) {
      const today = startOfDay(now);
      const title =
        start === today ? "Today" : start === startOfDay(now, -1) ? "Yesterday" : dayName(start, now);
      days.push({ start, title, events: [] });
    }
    days.at(-1)?.events.push(e);
  }
  return days;
}

/** Still there, as far as the analysis knows. If it died, nobody ended the event. */
export const isGoingOn = (e: Found, now: number): boolean =>
  e.end_ms === null && now - e.last_ms < 90 * SECOND;

export function length(ms: number): string {
  if (ms < MINUTE) return `${Math.max(1, Math.round(ms / SECOND))} s`;
  if (ms < 60 * MINUTE) return `${Math.round(ms / MINUTE)} min`;
  return `${(ms / (60 * MINUTE)).toFixed(1)} h`;
}

/** Events are kept longer than video. */
export const hasRecording = (e: Found, oldest: number | null | undefined): boolean =>
  typeof oldest === "number" && e.last_ms > oldest;

/** What is wrong with the detection, empty if nothing is or if it was never set up. */
export function detectionTrouble({ analyzer, cameras }: Overview, now: number): string {
  if (!analyzer || !analyzer.seen_ms) return "";
  if (!analyzer.running) return `Detection stopped at ${moment(analyzer.seen_ms, now)}. Recording is not affected.`;
  if (analyzer.error) return `Detection does not work: ${analyzer.error}. Recording is not affected.`;
  // A camera that is off is reported by the recorder already.
  const blind = cameras.filter((c) => c.state === "recording" && c.detect?.error);
  const [first] = blind;
  if (!first) return "";
  return blind.length === 1
    ? `Detection does not work on ${first.title}: ${first.detect?.error}.`
    : `Detection does not work on ${blind.length} cameras.`;
}

/** The event to jump to from a place on the time bar. */
export function eventNear(events: Found[], ms: number, tolerance: number): Found | undefined {
  let best: Found | undefined;
  for (const e of events) {
    if (ms < e.start_ms - tolerance || ms > e.last_ms + tolerance) continue;
    if (!best || Math.abs(e.start_ms - ms) < Math.abs(best.start_ms - ms)) best = e;
  }
  return best;
}

