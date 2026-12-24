/** Playing several cameras as if they were one recording. */

import type { Camera, Mark, Recorded } from "./api.ts";
import type { Range } from "./time.ts";

/** More than anybody can look at. */
export const MOST = 16;
/** So many play. Each is a whole recording in full size, and browsers decode only so many; the others show pictures. */
export const PLAYING = 4;
/** What is chosen without being asked. */
const USUAL = 4;

export const togetherLink = (cameras: string[], ms: number): string =>
  `#together/${Math.floor(ms)}?${cameras.map((c) => `camera=${encodeURIComponent(c)}`).join("&")}`;

/** This camera and others that belong to it. */
export function beside(all: Camera[], camera: Camera): string[] {
  const same = all.filter((c) => c !== camera && c.groups.some((g) => camera.groups.includes(g)));
  return [camera, ...same].slice(0, USUAL).map((c) => c.name);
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

export type Marks = Pick<Mark, "from_ms" | "to_ms">[];

/** Around an event, so that its beginning is not missed. */
const [BEFORE, AFTER] = [4000, 4000];

/** Times in which any camera saw something. The rest is quiet. */
export const eventful = (marks: Marks): Range[] => united([marks.map((m): Range => [m.from_ms - BEFORE, m.to_ms + AFTER])]);

/** What is common to both. */
export function common(a: Range[], b: Range[]): Range[] {
  return a.flatMap(([from, to]) =>
    b.filter(([c, d]) => d > from && c < to).map(([c, d]): Range => [Math.max(from, c), Math.min(to, d)]),
  );
}

/** A video needs some time to load, so it starts before it is needed. */
const SOON = 6000;
/** Nobody can follow a picture that changes more often. */
const HOLD = 3000;

/** The mark that matters now: the one that goes on, or the next one if it comes soon. */
function current(marks: Marks, ms: number, soon: number) {
  return marks.filter((m) => m.from_ms - soon <= ms && ms <= m.to_ms + AFTER).reduce<Marks[number] | undefined>((a, b) => (a && a.from_ms > b.from_ms ? a : b), undefined);
}

/**
 * Which cameras play: the large one, those that see something or soon will, then those that play already, then the first ones. What
 * plays stays as long as it can, because every change loads a video.
 */
export function players(cameras: string[], marks: Record<string, Marks>, ms: number, speed: number, playing: string[], large?: string, most = PLAYING): string[] {
  if (cameras.length <= most) return cameras;
  const rank = (name: string) => {
    const mark = current(marks[name] ?? [], ms, SOON * Math.max(speed, 1));
    const active = mark ? (mark.from_ms <= ms ? 0 : 1) : 2;
    if (name === large) return -1;
    return 100 * active + (playing.includes(name) ? 0 : 50) + cameras.indexOf(name);
  };
  const best = cameras.toSorted((a, b) => rank(a) - rank(b)).slice(0, most);
  return cameras.filter((name) => best.includes(name));
}

export interface Stage {
  camera: string;
  /** Time of the recording at which it became the large one. */
  since: number;
}
/** Which camera is large: the one on which something began last. It stays until something happens elsewhere. */
export function stage(cameras: string[], marks: Record<string, Marks>, ms: number, speed: number, now?: Stage): Stage | undefined {
  const [first] = cameras;
  if (first === undefined) return undefined;
  const kept = now && cameras.includes(now.camera) ? now : undefined;
  // Somebody went elsewhere on the time bar, so nothing is held.
  const jumped = !kept || ms < kept.since;
  if (kept && !jumped && ms - kept.since < HOLD * Math.max(speed, 1)) return kept;
  let best: { camera: string; from: number } | undefined;
  for (const camera of cameras) {
    const from = current(marks[camera] ?? [], ms, 0)?.from_ms;
    if (from !== undefined && (!best || from > best.from)) best = { camera, from };
  }
  const camera = best?.camera ?? kept?.camera ?? first;
  return kept?.camera === camera && !jumped ? kept : { camera, since: ms };
}

/** Asks for the first event after this one, given as `time-id`. */
type Ask = (after: string) => Promise<{ events: { id: number; start_ms: number }[] } | undefined>;
/** Nobody waits for more questions. */
const MOST_ASKED = 20;

/**
 * Where to go on for the next event, `undefined` if there is none. An event that the clock has reached already has no
 * recording, or it would play.
 */
export async function nextStart(ask: Ask, clock: number, lead: number): Promise<number | undefined | "failed"> {
  let after = `${Math.floor(clock)}-${Number.MAX_SAFE_INTEGER}`;
  for (let i = 0; i < MOST_ASKED; i++) {
    const page = await ask(after);
    if (!page) return "failed";
    const [event] = page.events;
    if (!event) return undefined;
    if (event.start_ms - lead > clock) return event.start_ms - lead;
    after = `${event.start_ms}-${event.id}`;
  }
  return "failed";
}

/** What was known, and what the server says about the time since `from`. */
export function extended(known: Recorded, tail: Recorded, from: number): Recorded {
  const join = (old: Range[], more: Range[]) => {
    const joined = old.filter(([a]) => a < from).map(([a, b]): Range => [a, Math.min(b, from)]);
    for (const [a, b] of more) {
      const last = joined.at(-1);
      if (last && a <= last[1]) last[1] = Math.max(last[1], b);
      else joined.push([a, b]);
    }
    return joined;
  };
  return { ranges: join(known.ranges, tail.ranges), damaged: join(known.damaged, tail.damaged) };
}
