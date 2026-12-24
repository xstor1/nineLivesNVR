/** What the page of exports says, without a browser. */

import type { Export } from "./api.ts";
import { fileName, lasts } from "./save.ts";
import { size } from "./storage.ts";
import { DAY, moment, startOfDay } from "./time.ts";

/** What a person called it, or the camera. */
export const titleOf = (e: Export): string => e.name ?? e.title;

export const isWaiting = (e: Export): boolean => e.done < 1 && e.error === null;

/** "Gate · Yesterday, 14:30 · 12 min · 1.2 GB" */
export function detailsOf(e: Export, now: number): string {
  const year = new Date(e.start_ms).getFullYear();
  const when = moment(e.start_ms, now);
  const parts = [
    e.name === null ? "" : e.title,
    // Days of other years look like those of this one.
    year === new Date(now).getFullYear() || when.includes(String(year)) ? when : `${when} ${year}`,
    e.speed ? `Time-lapse ${e.speed}× of ${lasts(e.end_ms - e.start_ms)}` : lasts(e.end_ms - e.start_ms),
    e.bytes ? size(e.bytes) : "",
    // Clocks are never quite exact, so less is no news.
    e.missing_ms >= 1000 ? `${lasts(e.missing_ms)} of it could not be saved` : "",
    e.damaged_ms ? `picture damaged for ${lasts(e.damaged_ms)}` : "",
  ];
  return parts.filter(Boolean).join(" · ");
}

/** What is happening with one that cannot be watched yet. */
export function progress(e: Export): string {
  if (e.error) return `Failed: ${e.error}`;
  return e.done > 0 ? `Being saved, ${Math.floor(e.done * 100)} %` : "Waiting to be saved";
}

export const nameOfFile = (e: Export): string => fileName(titleOf(e), e.start_ms, "mp4");

/** Those of a camera, or whose name or camera contains the words. */
export function find(list: Export[], words: string): Export[] {
  const wanted = words.toLowerCase().split(/\s+/).filter(Boolean);
  return list.filter((e) => {
    const text = `${e.name ?? ""} ${e.title} ${e.camera}`.toLowerCase();
    return wanted.every((w) => text.includes(w));
  });
}

/** Whether the recording it was made from may still be there to look around. */
export const isYoung = (e: Export, oldest: number | null | undefined): boolean =>
  oldest !== null && oldest !== undefined && startOfDay(e.start_ms) + DAY > oldest && e.end_ms > oldest;
