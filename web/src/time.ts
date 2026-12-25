/** Calculations with time that need no browser. Everything shown is local time. */

export type Range = [from: number, to: number];

export const SECOND = 1000;
export const MINUTE = 60 * SECOND;
export const HOUR = 60 * MINUTE;
/** Length of the time bar that stands for one calendar day, however long it is. */
export const DAY = 24 * HOUR;

const two = (n: number) => String(n).padStart(2, "0");

/** Local midnight at the start of the day `offset` days from the given time. */
export function startOfDay(ms: number, offset = 0): number {
  const d = new Date(ms);
  // Not a multiple of 24 hours: days with a clock change are 23 or 25 hours long.
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + offset).getTime();
}

/** The same time of day on another day. */
export function onDay(ms: number, day: number): number {
  const [t, d] = [new Date(ms), new Date(day)];
  return new Date(
    d.getFullYear(),
    d.getMonth(),
    d.getDate(),
    t.getHours(),
    t.getMinutes(),
    t.getSeconds(),
  ).getTime();
}

export function clock(ms: number, seconds = true): string {
  const d = new Date(ms);
  return `${two(d.getHours())}:${two(d.getMinutes())}${seconds ? `:${two(d.getSeconds())}` : ""}`;
}

/** "December 22", with the year if it is not the current one. */
export function dayName(ms: number, now: number): string {
  const sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
  return new Date(ms).toLocaleDateString("en-US", {
    month: "long",
    day: "numeric",
    year: sameYear ? undefined : "numeric",
  });
}

/** "Tue, Dec 22", for places with little room. */
export function shortDay(ms: number, now: number): string {
  const sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
  return new Date(ms).toLocaleDateString("en-US", {
    weekday: "short",
    month: "short",
    day: "numeric",
    year: sameYear ? undefined : "numeric",
  });
}

/** "from today", "from yesterday", "from Tue, Dec 22". */
export const fromDay = (ms: number, now: number): string =>
  `from ${ms >= startOfDay(now) ? "today" : ms >= startOfDay(now, -1) ? "yesterday" : shortDay(ms, now)}`;

export function fullDay(ms: number): string {
  return new Date(ms).toLocaleDateString("en-US", {
    weekday: "long",
    year: "numeric",
    month: "long",
    day: "numeric",
  });
}

/** "13:20" today, otherwise with the day. */
export function moment(ms: number, now: number): string {
  const time = clock(ms, false);
  if (ms >= startOfDay(now, 2)) return `${dayName(ms, now)}, ${time}`;
  if (ms >= startOfDay(now, 1)) return `tomorrow ${time}`;
  if (ms >= startOfDay(now)) return time;
  if (ms >= startOfDay(now, -1)) return `yesterday ${time}`;
  return `${dayName(ms, now)}, ${time}`;
}

/** The same inside of a sentence: "at 13:20", "yesterday at 13:20", "on December 22 at 13:20". */
export function when(ms: number, now: number): string {
  const time = `at ${clock(ms, false)}`;
  if (ms >= startOfDay(now)) return time;
  return ms >= startOfDay(now, -1) ? `yesterday ${time}` : `on ${dayName(ms, now)} ${time}`;
}

/** Reads 14:30, 14:30:05, 14.30, 1430 and 9, as seconds are rarely typed. */
export function parseClock(text: string): [number, number, number] | undefined {
  const plain = /^(\d{1,2})(\d{2})$/.exec(text.trim());
  const parts = plain ? plain.slice(1) : text.trim().split(/[:. ]/);
  if (parts.length > 3 || !parts.every((p) => /^\d{1,2}$/.test(p))) return undefined;
  const [h = 0, m = 0, s = 0] = parts.map(Number);
  return h < 24 && m < 60 && s < 60 ? [h, m, s] : undefined;
}

export function withClock(day: number, [h, m, s]: [number, number, number]): number {
  const d = new Date(day);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate(), h, m, s).getTime();
}

/** Days of the month and the number of empty places before the first Monday. */
export function month(ms: number): { days: number[]; empty: number } {
  const d = new Date(ms);
  const [y, m] = [d.getFullYear(), d.getMonth()];
  const count = new Date(y, m + 1, 0).getDate();
  return {
    days: Array.from({ length: count }, (_, i) => new Date(y, m, i + 1).getTime()),
    empty: (new Date(y, m, 1).getDay() + 6) % 7,
  };
}

/** The part of time that the bar shows. With live video a day is the last 24 hours, not the empty rest of today. */
export function view(at: number, span: number, live = false): Range {
  if (span >= DAY && live) return [at - DAY, at];
  if (span >= DAY) return [startOfDay(at), startOfDay(at, 1)];
  return [at - span / 2, at + span / 2];
}

const STEPS = [1, 2, 5, 10, 15, 20, 30, 60, 120, 180, 240, 360].map((m) => m * MINUTE);

/** Times to write above the bar so that labels do not touch. */
export function ticks([from, to]: Range, width: number, spacing = 72): number[] {
  const step = STEPS.find((s) => (s / (to - from)) * width >= spacing) ?? 6 * HOUR;
  const list: number[] = [];
  // Counted from local midnight and by the calendar, so 6:00 stays 6:00 when clocks change.
  for (let day = startOfDay(from); day < to; day = startOfDay(day, 1)) {
    const d = new Date(day);
    for (let i = 0; i * step < DAY; i++) {
      const t = new Date(d.getFullYear(), d.getMonth(), d.getDate(), 0, (i * step) / MINUTE).getTime();
      if (t >= from && t <= to && t !== list.at(-1)) list.push(t);
    }
  }
  return list;
}

/** Periods without a recording inside `[from, to]`. */
export function gaps(ranges: Range[], [from, to]: Range): Range[] {
  const list: Range[] = [];
  let at = from;
  for (const [a, b] of ranges) {
    if (a > at && at < to) list.push([at, Math.min(a, to)]);
    at = Math.max(at, b);
  }
  if (at < to) list.push([at, to]);
  return list;
}

export const recordedAt = (ranges: Range[], ms: number): boolean =>
  ranges.some(([a, b]) => a <= ms && ms < b);

/** The time itself if something was recorded then, otherwise the next recording. */
export function nearestRecorded(ranges: Range[], ms: number): number | undefined {
  const next = ranges.find(([, to]) => to > ms);
  return next && Math.max(next[0], ms);
}

/** Columns that make the pictures of a wall as large as possible. */
export function wallColumns(count: number, width: number, height: number): number {
  let [best, size] = [1, 0];
  for (let columns = 1; columns <= count; columns++) {
    const rows = Math.ceil(count / columns);
    const w = Math.min(width / columns, (height / rows) * (16 / 9));
    if (w > size) [best, size] = [columns, w];
  }
  return best;
}

/** As many columns as fit, or a few less if that avoids an almost empty last row. */
export function gridColumns(count: number, width: number, narrowest: number, gap: number): number {
  const most = Math.max(Math.floor((width + gap) / (narrowest + gap)), 1);
  const empty = (columns: number) => (columns - (count % columns)) % columns;
  let best = Math.min(most, Math.max(count, 1));
  for (let columns = best - 1; columns >= Math.max(most * 0.6, 2); columns--) {
    if (empty(columns) < empty(best)) best = columns;
  }
  return best;
}

/** A piece of video: where it is in the player and when it was recorded. */
export interface Piece {
  start: number;
  duration: number;
  programDateTime: number | null;
}

/** Whether the player already has the given time in its playlist. */
export const covers = (pieces: Piece[], ms: number): boolean =>
  pieces.some(
    (p) =>
      p.programDateTime !== null &&
      p.programDateTime <= ms &&
      ms < p.programDateTime + p.duration * 1000,
  );

/** Position in the player, in seconds, of a wall clock time. */
export function positionOf(pieces: Piece[], ms: number): number {
  let result = 0;
  for (const p of pieces) {
    if (p.programDateTime === null || p.programDateTime > ms) break;
    const inside = Math.min((ms - p.programDateTime) / 1000, p.duration);
    result = p.start + inside;
  }
  return result;
}

/** Wall clock time of a position in the player. */
export function timeOf(pieces: Piece[], position: number): number | undefined {
  const p = pieces.findLast((p) => p.start <= position + 0.001) ?? pieces[0];
  if (!p || p.programDateTime === null) return undefined;
  return p.programDateTime + (position - p.start) * 1000;
}
