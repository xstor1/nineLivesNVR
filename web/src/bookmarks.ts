/** Moments that somebody has marked: what the page says about them, without a browser. */

import { lasts } from "./save.ts";
import { clock, dayName, startOfDay } from "./time.ts";

export interface Bookmark {
  id: number;
  camera: string;
  start_ms: number;
  /** The same as the start for a single moment. */
  end_ms: number;
  text: string;
  /** The person or the program that marked it. */
  source: string | null;
}
/** Another program that may ask with a key. */
export interface ProgramKey {
  name: string;
  /** It may also read, not only add bookmarks. */
  reads: boolean;
  /** Between home and away. */
  switches?: boolean;
  /** `null` stands for all. */
  cameras: string[] | null;
  made_ms: number;
  used_ms: number | null;
}

export const LONGEST_TEXT = 200;

export const titleOf = (b: Bookmark): string => b.text || "Bookmark";

/** "Gate · 14:30:05 · 12 s · by Doorbell" */
export function detailsOf(b: Bookmark, camera: string): string {
  const long = b.end_ms - b.start_ms;
  return [camera, clock(b.start_ms), long >= 1000 && lasts(long), b.source && `by ${b.source}`].filter(Boolean).join(" · ");
}

/** A camera that marks its own motion can have more in a day than comes at once. */
export async function allBookmarks(get: (to: number) => Promise<{ bookmarks: Bookmark[]; more: boolean }>, to: number): Promise<Bookmark[]> {
  const all = new Map<number, Bookmark>();
  for (let page = 0; page < 6; page++) {
    const { bookmarks, more } = await get(to);
    for (const b of bookmarks) all.set(b.id, b);
    const last = bookmarks.at(-1);
    // Several can begin at the same moment.
    if (!more || !last || last.start_ms + 1 >= to) break;
    to = last.start_ms + 1;
  }
  return [...all.values()];
}

/** The latest day first, as the list comes. */
export function byDay(list: Bookmark[], now: number): { day: string; list: Bookmark[] }[] {
  const days: { start: number; day: string; list: Bookmark[] }[] = [];
  for (const b of list) {
    const start = startOfDay(b.start_ms);
    const last = days.at(-1);
    if (last?.start === start) last.list.push(b);
    else {
      const day = start === startOfDay(now) ? "Today" : start === startOfDay(now, -1) ? "Yesterday" : dayName(start, now);
      days.push({ start, day, list: [b] });
    }
  }
  return days;
}

export function find(list: Bookmark[], words: string, title: (camera: string) => string): Bookmark[] {
  const wanted = words.toLowerCase().split(/\s+/).filter(Boolean);
  return list.filter((b) => {
    const text = `${titleOf(b)} ${title(b.camera)} ${b.camera} ${b.source ?? ""}`.toLowerCase();
    return wanted.every((w) => text.includes(w));
  });
}

/** What another program sends, ready to be tried in a terminal. */
export const example = (origin: string, key: string, camera: string): string =>
  `curl ${origin}/api/bookmarks \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"camera": "${camera}", "text": "Doorbell"}'`;

/** For a key that may switch between home and away. */
export const switchExample = (origin: string, key: string): string =>
  `curl -X PUT ${origin}/api/mode \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"away": true}'`;

/** What a key allows, in a few words. */
export const allows = (k: Pick<ProgramKey, "reads" | "switches">): string =>
  `${k.reads ? "Reads and adds bookmarks" : "Adds bookmarks"}${k.switches ? ", switches home and away" : ""}`;

/** Where a program with a key that may read finds a camera. */
export function addresses(origin: string, camera: string): [what: string, address: string][] {
  const base = `${origin}/api/cameras/${encodeURIComponent(camera)}`;
  return [
    ["Picture", `${base}/picture.jpg`],
    ["Live video", `${base}/live.mp4`],
    ["Live video in full size", `${base}/live.mp4?full=true`],
  ];
}
