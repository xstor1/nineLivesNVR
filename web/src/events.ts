/** What the list of events needs and no browser is involved in. */

import type { Found, Mark, Overview, Page } from "./api.ts";
import { spotFrom } from "./spot.ts";
import {
  DAY,
  clock,
  dayName,
  MINUTE,
  moment,
  parseClock,
  type Range,
  SECOND,
  shortDay,
  startOfDay,
  withClock,
} from "./time.ts";

export const OBJECTS = {
  person: ["Person", "People"],
  car: ["Car", "Cars"],
  truck: ["Truck", "Trucks"],
  bus: ["Bus", "Buses"],
  bicycle: ["Bicycle", "Bicycles"],
  motorcycle: ["Motorcycle", "Motorcycles"],
  dog: ["Dog", "Dogs"],
  cat: ["Cat", "Cats"],
  bird: ["Bird", "Birds"],
  horse: ["Horse", "Horses"],
  cow: ["Cow", "Cows"],
  sheep: ["Sheep", "Sheep"],
  bear: ["Bear", "Bears"],
} as const;
export type ObjectName = keyof typeof OBJECTS;

/** Who chose cars before trucks could be chosen does not know what is missed. */
export const missesTrucks = (objects: readonly ObjectName[]): boolean => objects.includes("car") && !objects.includes("truck");

/** What is worth offering: what a camera looks for, and what is chosen already. Older events may be of any kind. */
export function kindsOf({ cameras }: Pick<Overview, "cameras">, chosen: ObjectName[] = []): [ObjectName, string][] {
  const wanted = new Set([...chosen, ...cameras.flatMap((c) => c.detect?.objects ?? [])]);
  const all = Object.entries(OBJECTS).map(([name, [, many]]): [ObjectName, string] => [name as ObjectName, many]);
  return cameras.some((c) => c.detect) ? all.filter(([name]) => wanted.has(name)) : all;
}

/** The other opinion is doubt, not proof. */
export const isDoubtful = (e: Found): boolean => e.description?.confirmed === false;

/** Who or what it was, as well as it is known. */
export const nameOf = (e: Found): string =>
  e.recognised.name ?? e.recognised.plate_name ?? OBJECTS[e.object][0] + (isDoubtful(e) ? "?" : "");

/** Everybody who was recognised during a visit, or what it was. Who comes along with somebody known is not hidden. */
export function namesOf({ events, best }: Visit): string {
  const known = events.toReversed().flatMap((e) => e.recognised.name ?? e.recognised.plate_name ?? []);
  const strange = known.length ? events.filter((e) => e.recognised.face && !e.recognised.name) : [];
  known.push(...strange.map((e) => (e.object === "person" ? "unknown face" : `unknown ${OBJECTS[e.object][0].toLowerCase()}`)));
  return [...new Set(known)].join(", ") || nameOf(best);
}
/** Number plates of a visit that have no name. */
export const platesIn = ({ events }: Visit): string =>
  [...new Set(events.flatMap((e) => (e.recognised.plate_name ? [] : (e.recognised.plate ?? []))))].join(", ");

/** `52 km/h`, or nothing if it was not measured. */
/** Only these are measured. */
export const VEHICLES: ObjectName[] = ["car", "truck", "bus", "bicycle", "motorcycle"];
/** Of several that belong together it is the fastest that somebody wants to know. */
export const fastest = <T extends Pick<Found, "speed">>(events: T[]): T | undefined =>
  events.filter((e) => e.speed).sort((a, b) => (b.speed?.kmh ?? 0) - (a.speed?.kmh ?? 0))[0];
export const speedText = ({ speed }: Pick<Found, "speed">): string => (speed ? `${Math.round(speed.kmh)} km/h` : "");

/** Playback starts a little earlier, to see where the object came from. */
export const LEAD = 3 * SECOND;

export interface Choice {
  objects: ObjectName[];
  cameras: string[];
  zone?: string;
  /** Another zone where it was before. */
  from?: string;
  /** Any time of the first day to show. */
  day?: number;
  /** The last day, if there are more. */
  until?: number;
  /** Only this part of every day, in minutes after midnight. A night belongs to the day it begins. */
  hours?: [from: number, to: number];
  /** Exactly this time, such as when nobody was at home. A chosen day counts instead. */
  during?: Range;
  /** Leaves out what was shorter, in seconds. */
  long?: number;
  /** Only what drove at least so fast, in km/h. */
  fast?: number;
  /** What should be in the picture. */
  text?: string;
  /** Numbers of events. What looks most like them comes first. */
  like?: number[];
  /** Numbers of events that are something else. */
  unlike?: number[];
  /** Something drawn around in a picture, see `spot.ts`. */
  spot?: string;
  /** Without events the language model doubts. */
  sure?: boolean;
  /** Number of a known person, or "unknown" for faces, cats and dogs without a name. */
  person?: string;
  /** Part of a number plate. */
  plate?: string;
}

const isObject = (name: string): name is ObjectName => Object.hasOwn(OBJECTS, name);

/** Reads what fields for dates write. While somebody types a year, it is 0002 for a moment. */
export function parseDay(text: string): number | undefined {
  const [year, month, day] = text.split("-").map(Number);
  if (!year || !month || !day || year < 2000) return undefined;
  const ms = new Date(year, month - 1, day).getTime();
  return Number.isFinite(ms) ? ms : undefined;
}

function parseHours(text: string): [number, number] | undefined {
  const [from, to] = text.split("-").map((t) => parseClock(t));
  if (!from || !to) return undefined;
  const hours: [number, number] = [from[0] * 60 + from[1], to[0] * 60 + to[1]];
  return hours[0] === hours[1] ? undefined : hours;
}
function parseDuring(text: string): Range | undefined {
  const [, from, to] = (/^(\d{12,14})-(\d{12,14})$/.exec(text) ?? []).map(Number);
  return from && to && from < to ? [from, to] : undefined;
}
const two = (n: number) => String(n).padStart(2, "0");
/** 90 is 01:30. */
export const hoursText = (minutes: number): string => `${two(Math.floor(minutes / 60))}:${two(minutes % 60)}`;

/** The choice is a part of the address, so that it can be bookmarked and "back" returns to it. */
export function parseChoice(address: string): Choice {
  const values = new URLSearchParams(address);
  const list = (name: string) => (values.get(name) ?? "").split(",").filter(Boolean);
  const numbers = (name: string) => {
    const all = list(name).filter((n) => /^\d{1,15}$/.test(n)).map(Number);
    return all.length ? [...new Set(all)].slice(0, MOST_EXAMPLES) : undefined;
  };
  let [day, until] = [parseDay(values.get("day") ?? ""), parseDay(values.get("until") ?? "")];
  if (day !== undefined && until !== undefined && until < day) [day, until] = [until, day];
  return {
    objects: list("object").filter(isObject),
    cameras: list("camera"),
    zone: values.get("zone") || undefined,
    from: (values.get("zone") && values.get("from")) || undefined,
    day: day ?? until,
    until: until === day ? undefined : until,
    hours: parseHours(values.get("hours") ?? ""),
    during: day === undefined && until === undefined ? parseDuring(values.get("during") ?? "") : undefined,
    long: Math.floor(Math.max(Number(values.get("long")) || 0, 0)) || undefined,
    fast: Math.floor(Math.min(Math.max(Number(values.get("fast")) || 0, 0), 300)) || undefined,
    text: values.get("text")?.trim() || undefined,
    like: numbers("like"),
    unlike: numbers("unlike"),
    spot: spotFrom(values.get("spot") ?? "") && (values.get("spot") ?? undefined),
    sure: values.has("sure") || undefined,
    person: /^(\d+|unknown)$/.exec(values.get("person") ?? "")?.[0],
    plate: values.get("plate")?.trim() || undefined,
  };
}

/** `2026-12-24`, as fields for dates write it. */
export function dateText(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getFullYear()).padStart(4, "0")}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

export function choiceAddress(choice: Choice): string {
  const { objects, cameras, zone, from, day, until, hours, during, long, fast, text: question, like, unlike, spot, sure, person, plate } = choice;
  const values = new URLSearchParams();
  if (question) values.set("text", question);
  if (spot) values.set("spot", spot);
  if (like) values.set("like", like.join(","));
  if (unlike) values.set("unlike", unlike.join(","));
  if (objects.length) values.set("object", objects.join(","));
  if (cameras.length) values.set("camera", cameras.join(","));
  if (zone) values.set("zone", zone);
  if (zone && from) values.set("from", from);
  if (day !== undefined) values.set("day", dateText(day));
  if (day !== undefined && until !== undefined) values.set("until", dateText(until));
  if (hours) values.set("hours", hours.map(hoursText).join("-"));
  if (during && day === undefined && !hours) values.set("during", during.map(Math.round).join("-"));
  if (long) values.set("long", String(long));
  if (fast) values.set("fast", String(fast));
  if (sure) values.set("sure", "1");
  if (person) values.set("person", person);
  if (plate) values.set("plate", plate);
  const text = values.toString().replaceAll("%2C", ",").replaceAll("%3A", ":").replaceAll("%40", "@");
  return text && `?${text}`;
}

/** Whether the best results come first instead of the newest. Such a list has no further pages. */
export const isRanked = (choice: Choice): boolean => choice.text !== undefined || isCompared(choice);
/** With examples. A description that is typed then counts instead. */
export const isCompared = ({ text, like, spot }: Choice): boolean =>
  text === undefined && (like !== undefined || spot !== undefined);

/** The server takes no more. */
const MOST_EXAMPLES = 100;
/** Says of an event that it fits, that it does not, or nothing any more. */
export function exemplify(choice: Choice, id: number, fits?: boolean): Choice {
  const change = (list: number[] | undefined, add: boolean) => {
    const others = (list ?? []).filter((i) => i !== id);
    const all = add ? [...others, id].slice(-MOST_EXAMPLES) : others;
    return all.length ? all : undefined;
  };
  return { ...choice, like: change(choice.like, fits === true), unlike: change(choice.unlike, fits === false) };
}

/** Whoever was seen somewhere is soon seen by the camera beside it. */
const NEARBY = 5 * MINUTE;
/** What cameras saw shortly before and after the examples. */
export function nearbyQuery(choice: Choice, seen: Range[]): string {
  const values = new URLSearchParams(choiceQuery({ ...choice, like: undefined, unlike: undefined, spot: undefined }, 0));
  const times = seen.slice(-MOST_DAYS).map(([a, b]) => `${Math.floor(a - NEARBY)}-${Math.ceil(b + NEARBY)}`);
  values.set("periods", times.join(","));
  return values.toString().replaceAll("%2C", ",");
}

/** Leads to what looks like this event. People are not compared with cars. */
export const similarLink = (e: Found): string => `#events${choiceAddress({ objects: [e.object], cameras: [], like: [e.id] })}`;

/** How many days are searched if only hours are chosen. */
export const DAYS = 31;
/** The server does not accept more. */
const MOST_DAYS = 62;

/** The times to search. Days with a clock change are shorter or longer, so the calendar counts. */
export function periods({ day, until, hours, during }: Choice, now: number): Range[] {
  if (day === undefined && !hours) return during ? [[Math.round(during[0]), Math.round(during[1])]] : [];
  const last = startOfDay(until ?? day ?? now);
  if (!hours) return [[startOfDay(day ?? now), startOfDay(last, 1)]];
  const [from, to] = hours;
  const first = day === undefined ? startOfDay(last, 1 - DAYS) : startOfDay(day);
  const list: Range[] = [];
  for (let d = last; d >= first && list.length < MOST_DAYS; d = startOfDay(d, -1)) {
    const at = (day: number, minutes: number) => withClock(day, [Math.floor(minutes / 60), minutes % 60, 0]);
    list.push([at(d, from), at(to > from ? d : startOfDay(d, 1), to)]);
  }
  return list.filter(([a, b]) => a < b).reverse();
}

/** Plays an event. The rest of the address tells the video which ones come before and after. */
export const eventLink = (e: Found, choice?: Choice): string =>
  `#camera/${e.camera}/${Math.max(e.start_ms - LEAD, 0)}?event=${e.id}&${(choice && choiceAddress(choice).slice(1)) || "all=1"}`;

/** Something was chosen that does not exist, such as the hour that is left out in spring. */
export const isEmpty = (choice: Choice, now: number): boolean =>
  (choice.day !== undefined || choice.hours !== undefined) && periods(choice, now).length === 0;

/** The language model reads what happened in a few days, not more. The server refuses the rest. */
const MOST_SUMMED = 8 * DAY;
/** Whether it can say what was worth knowing in what is chosen. */
export function canSumUp(choice: Choice, now: number): boolean {
  const times = periods(choice, now);
  const [first, last] = [times[0], times.at(-1)];
  return !isRanked(choice) && !!first && !!last && last[1] - first[0] <= MOST_SUMMED;
}

/** The first day that is searched if there are more than possible. */
export function cutTo({ day, until, hours }: Choice): number | undefined {
  if (!hours || day === undefined || until === undefined) return undefined;
  const first = startOfDay(until, 1 - MOST_DAYS);
  return first > startOfDay(day) ? first : undefined;
}

/** The same choice as the server understands it. */
export function choiceQuery(choice: Choice, now: number): string {
  const { objects, cameras, zone, from, long, fast, text, like, unlike, spot, sure, person, plate } = choice;
  const values = new URLSearchParams();
  if (text) values.set("text", text);
  else if (isCompared(choice)) {
    if (spot) values.set("spot", spot);
    if (like) values.set("like", like.join(","));
    if (unlike) values.set("unlike", unlike.join(","));
  }
  if (objects.length) values.set("object", objects.join(","));
  if (cameras.length) values.set("camera", cameras.join(","));
  if (zone) values.set("zone", zone);
  if (zone && from) values.set("came_from", from);
  const times = periods(choice, now);
  if (times.length) values.set("periods", times.map((t) => t.join("-")).join(","));
  if (long) values.set("min_ms", String(long * SECOND));
  if (fast) values.set("min_kmh", String(fast));
  if (sure) values.set("hide_doubtful", "true");
  if (person) values.set("person", person);
  if (plate) values.set("plate", plate);
  return values.toString().replaceAll("%2C", ",").replaceAll("%40", "@");
}

/** From which zones somebody can have come into the chosen ones: those of the same cameras. */
export function zonesBefore(cameras: { detect?: { zones: string[] } | null }[], chosen: string[]): string[] {
  const same = cameras.map((c) => c.detect?.zones ?? []).filter((zones) => zones.some((z) => chosen.includes(z)));
  return [...new Set(same.flat())].filter((z) => !chosen.includes(z)).sort((a, b) => a.localeCompare(b));
}

/** The night that ended this morning, or the one before if this one has only begun. */
export const lastNight = (now: number): Pick<Choice, "day" | "until" | "hours"> => ({
  day: startOfDay(now, -1),
  until: undefined,
  hours: [22 * 60, 6 * 60],
});

/** The chosen time in a few words. */
export function timeText({ day, until, hours, during }: Choice, now: number): string {
  if (during && day === undefined && !hours) return `${moment(during[0], now)}–${clock(during[1], false)}`;
  const name = (ms: number) =>
    startOfDay(ms) === startOfDay(now) ? "Today" : startOfDay(ms) === startOfDay(now, -1) ? "Yesterday" : shortDay(ms, now);
  const days = day === undefined ? "" : until === undefined ? name(day) : `${name(day)} to ${name(until).replace(/^[TY]/, (c) => c.toLowerCase())}`;
  const part = hours ? hours.map(hoursText).join("–") : "";
  return [days, part].filter(Boolean).join(", ");
}

/** Newest first, each once, in its latest state. */
export function merge(known: Found[], news: Found[]): Found[] {
  const all = new Map([...known, ...news].map((e) => [e.id, e]));
  return [...all.values()].sort((a, b) => b.start_ms - a.start_ms || b.id - a.id);
}

/**
 * Brings what is shown up to date and keeps newer events apart, so that nothing moves under a finger.
 * `page` holds the newest events; `next` says that there are older ones. `hole` means that
 * events may be missing between the page and what is shown.
 */
export function update(
  shown: Found[],
  { events: page, next }: Page,
): { shown: Found[]; waiting: Found[]; hole: boolean } {
  const first = shown[0];
  if (!first) return { shown: page, waiting: [], hole: false };
  const known = new Set(shown.map((e) => e.id));
  const latest = new Set(page.map((e) => e.id));
  const oldest = next === null ? undefined : page.at(-1);
  if (oldest && oldest.start_ms > first.start_ms) return { shown, waiting: page, hole: true };
  // What the server leaves out now does not fit the choice any more, for example because it is doubted.
  const still = shown.filter((e) => latest.has(e.id) || (oldest && e.start_ms <= oldest.start_ms));
  // An event begins a little before it is found, so it may belong between the known ones.
  const waiting = page.filter((e) => !known.has(e.id) && e.start_ms > (shown.at(-1)?.start_ms ?? 0));
  return { shown: merge(still, page.filter((e) => known.has(e.id))), waiting, hole: false };
}

/** Events that belong together, such as somebody who walks in and out. */
export interface Visit {
  /** Newest first. */
  events: Found[];
  /** The one with the best picture. */
  best: Found;
}

/** So much time may pass between two events of one visit. */
const PAUSE = 2 * MINUTE;

/** Joins events of the same kind that follow closely, unless they are in `apart`. */
export function visits(events: Found[], apart: ReadonlySet<number> = new Set()): Visit[] {
  const list: Visit[] = [];
  const open = new Map<string, Visit>();
  for (const e of events) {
    const kind = `${e.camera} ${e.object} ${isDoubtful(e)}`;
    const visit = open.get(kind);
    const later = visit?.events.at(-1);
    if (visit && later && !apart.has(e.id) && later.start_ms - e.last_ms < PAUSE) {
      visit.events.push(e);
      if (e.score > visit.best.score) visit.best = e;
    } else {
      const fresh = { events: [e], best: e };
      list.push(fresh);
      open.set(kind, fresh);
    }
  }
  return list;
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

/** The longest part of an event that a glance shows. Every second is loaded in full size. */
const GLANCE = 8 * SECOND;

/** The part of the recording that tells most about an event: around its best picture. */
export function glance(e: Found, now: number): Range {
  const [first, last] = [e.start_ms - SECOND, Math.min(e.last_ms + SECOND, now)];
  const from = Math.max(first, Math.min(e.best_ms - GLANCE / 2, last - GLANCE));
  return [from, Math.max(Math.min(from + GLANCE, last), from + SECOND)];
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

/** What was seen, such as "Person and dog, 3 times". */
export function markTitle({ objects, count, sure }: Mark): string {
  const names = objects.map((o, i) => (i ? OBJECTS[o][0].toLowerCase() : OBJECTS[o][0]));
  const last = names.length > 1 ? ` and ${names.pop()}` : "";
  return `${names.join(", ")}${last}${sure ? "" : "?"}${count > 1 ? `, ${count} events` : ""}`;
}

/** Where to jump to from a place on the time bar. Inside a long mark the place itself counts. */
export function markNear(marks: Mark[], ms: number, tolerance: number): number | undefined {
  let best: Mark | undefined;
  for (const m of marks) {
    if (ms < m.from_ms - tolerance || ms > m.to_ms + tolerance) continue;
    if (!best || Math.abs(m.from_ms - ms) < Math.abs(best.from_ms - ms)) best = m;
  }
  if (!best || (best.count > 1 && ms - best.from_ms > tolerance)) return undefined;
  return best.from_ms;
}

/**
 * How similar the best picture is if the thing is really there. Measured on the demo only: 0.13 for
 * something present, 0.07 for something absent. So it decides about a sentence, not about results.
 */
export const FITS = 0.1;
