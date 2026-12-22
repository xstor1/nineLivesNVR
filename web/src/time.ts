/** Calculations with time that need no browser. */

export type Range = [from: number, to: number];

/** Local midnight at the start of the day `offset` days from the given time. */
export function startOfDay(ms: number, offset = 0): number {
  const d = new Date(ms);
  // Not a multiple of 24 hours: days with a clock change are 23 or 25 hours long.
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + offset).getTime();
}

/** Value of `<input type="date">` for a time. */
export function dayValue(ms: number): string {
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

export function parseDay(value: string): number | undefined {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
  if (!m) return undefined;
  return new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])).getTime();
}

/** The time itself if something was recorded then, otherwise the next recording. */
export function nearestRecorded(ranges: Range[], ms: number): number | undefined {
  const next = ranges.find(([, to]) => to > ms);
  return next && Math.max(next[0], ms);
}

/** A piece of video: where it is in the player and when it was recorded. */
export interface Piece {
  start: number;
  duration: number;
  programDateTime: number | null;
}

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
