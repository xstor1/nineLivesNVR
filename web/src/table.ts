/** Events as a table for a spreadsheet, without a browser. */

import type { Found } from "./api.ts";
import { dateText, eventLink, isDoubtful, OBJECTS } from "./events.ts";
import { clock, SECOND } from "./time.ts";

/** The server gives out so many at once. */
export const AT_ONCE = 500;
/** Enough for months, and small enough for a phone. */
export const MOST = 10_000;

const HEAD = ["Start", "End", "Seconds", "Camera", "What", "Name", "Number plate", "Zones", "km/h", "Description", "Link"];

/** Spreadsheets divide columns by a semicolon where numbers are written with a comma. */
export const divider = (language?: string): string => (new Intl.NumberFormat(language).format(1.5).includes(",") ? ";" : ",");

/** Signs on a van and descriptions come from outside. A cell that begins like this would be calculated. */
const plain = (text: string): string => (/^[\s]*[=+\-@]/.test(text) ? `'${text}` : text);
const cell = (value: string | number): string =>
  typeof value === "number" ? String(value) : `"${plain(value).replaceAll('"', '""')}"`;

/** `2026-12-25 21:03:12`, which every spreadsheet takes for a time. */
const stamp = (ms: number): string => `${dateText(ms)} ${clock(ms)}`;

/** The oldest first, as one reads a report. */
export function table(events: Found[], titles: ReadonlyMap<string, string>, page: string, by = divider()): string {
  const rows = events.toSorted((a, b) => a.start_ms - b.start_ms || a.id - b.id).map((e) => [
    stamp(e.start_ms),
    e.end_ms === null ? "" : stamp(e.last_ms),
    Math.round((e.last_ms - e.start_ms) / SECOND),
    titles.get(e.camera) ?? e.camera,
    OBJECTS[e.object][0] + (isDoubtful(e) ? "?" : ""),
    e.recognised.name ?? e.recognised.plate_name ?? "",
    e.recognised.plate ?? "",
    [...new Set(e.zones)].join(", "),
    e.speed ? Math.round(e.speed.kmh) : "",
    e.description?.text ?? "",
    page + eventLink(e),
  ]);
  // Without the mark at the beginning Excel does not read names with accents.
  return `\uFEFF${[HEAD, ...rows].map((row) => row.map(cell).join(by)).join("\r\n")}\r\n`;
}

/** Everything that fits the question, page by page. `more` if it was too much. */
export async function collect(
  load: (before: string | undefined) => Promise<{ events: Found[]; next: string | null }>,
): Promise<{ events: Found[]; more: boolean }> {
  const all = new Map<number, Found>();
  let before: string | undefined;
  for (;;) {
    const page = await load(before);
    for (const e of page.events) all.set(e.id, e);
    if (page.next === null) return { events: [...all.values()], more: false };
    if (all.size >= MOST) return { events: [...all.values()], more: true };
    before = page.next;
  }
}
