/** What saving a part of a recording needs and no browser is involved in. */

import { clock, DAY, HOUR, MINUTE, type Range, SECOND } from "./time.ts";

/** The server gives out at most this much at once. */
export const LONGEST = HOUR;
/** The most that it keeps as one export. */
export const LONGEST_KEPT = DAY;
const AROUND = 30 * SECOND;

/** Half a minute on both sides of what is on the screen, but nothing from the future. */
export function around(at: number, now: number): Range {
  const to = Math.floor(Math.min(at + AROUND, now));
  return [to - 2 * AROUND, to];
}

/** A whole event with a little before and after it. */
export function aroundEvent(e: { start_ms: number; last_ms: number }, now: number): Range {
  const from = e.start_ms - 5 * SECOND;
  return [from, Math.min(e.last_ms + 5 * SECOND, now, from + LONGEST)];
}

/** Moves one end. If it passes the other one, that goes along. */
export function moveStart([from, to]: Range, at: number, now: number): Range {
  // Players know fractions, and an hour with a fraction is longer than an hour.
  const ms = Math.floor(at);
  const kept = Math.min(Math.max(to - from, SECOND), LONGEST);
  return ms < to ? [ms, to] : [ms, Math.max(Math.min(ms + kept, now), ms + SECOND)];
}
export function moveEnd([from, to]: Range, at: number): Range {
  const ms = Math.floor(at);
  const kept = Math.min(Math.max(to - from, SECOND), LONGEST);
  return ms > from ? [from, ms] : [ms - kept, ms];
}

/** Why a part cannot be downloaded or kept; empty if it can. */
export function refused(ms: number, recorded: boolean, keeps: boolean): { download: string; keep: string } {
  if (!recorded) {
    const nothing = "Nothing was recorded in this part.";
    return { download: nothing, keep: nothing };
  }
  return {
    download: ms <= LONGEST ? "" : keeps ? "More than an hour can only be kept on the server." : "At most one hour at once.",
    keep: ms <= LONGEST_KEPT ? "" : "At most 24 hours at once.",
  };
}

export function lasts(ms: number): string {
  const seconds = Math.max(Math.round(ms / SECOND), 1);
  if (seconds < 60) return `${seconds} s`;
  if (ms >= HOUR - SECOND / 2) {
    const minutes = Math.round((ms % HOUR) / MINUTE);
    return `${Math.floor((ms + SECOND / 2) / HOUR)} h${minutes ? ` ${minutes} min` : ""}`;
  }
  return `${Math.floor(seconds / 60)} min${seconds % 60 ? ` ${seconds % 60} s` : ""}`;
}

/** "Gate 2026-12-24 14.30.05.mp4": sorts by time, and every system accepts it. */
export function fileName(title: string, ms: number, ending: string): string {
  const d = new Date(ms);
  const two = (n: number) => String(n).padStart(2, "0");
  const day = `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
  const name = title.replace(/[\\/:*?"<>|\u0000-\u001f]+/g, " ").replace(/\s+/g, " ").trim();
  return `${name || "Camera"} ${day} ${clock(ms).replaceAll(":", ".")}.${ending}`;
}
