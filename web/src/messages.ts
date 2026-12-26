/** Whom to tell about what: `[[notify]]` on the web. */

import type { Bookmark } from "./bookmarks.ts";
import { type ObjectName, VEHICLES } from "./events.ts";
import { read } from "./settings.ts";
import type { Patch } from "./setup.ts";

/** Whether it matters if somebody is at home. */
export type When = "always" | "home" | "away";
export const WHEN: [When, string][] = [
  ["always", "Always"],
  ["away", "When away"],
  ["home", "When at home"],
];

/** As the server shows it, without the address and the token. */
export interface Rule {
  name: string;
  enabled?: boolean;
  host: string | null;
  format?: "ntfy" | "json";
  token: boolean;
  events?: boolean;
  cameras?: string[];
  /** All cameras in these groups as well. */
  groups?: string[];
  objects?: ObjectName[];
  zones?: string[];
  /** Zones where it was before. */
  came_from?: string[];
  min_kmh?: number;
  when?: When;
  from?: string;
  to?: string;
  timezone?: string;
  checked?: boolean;
  pause_s?: number;
  picture?: boolean;
  /** With the highest priority. */
  alarm?: boolean;
  bookmarks?: boolean;
  bookmark_texts?: string[];
  troubles?: boolean;
  /** Time of the day for a summary. */
  daily?: string;
  web?: string;
}

export interface RuleForm {
  name: string;
  format: "ntfy" | "json";
  /** Empty means that the known one stays. */
  url: string;
  token: string;
  events: boolean;
  cameras: string[];
  groups: string[];
  objects: ObjectName[];
  zones: string[];
  cameFrom: string[];
  /** km/h, or empty for everything. */
  fast: string;
  when: When;
  hours: boolean;
  from: string;
  to: string;
  checked: boolean;
  /** Minutes. */
  pause: string;
  picture: boolean;
  alarm: boolean;
  /** What other programs mark and what cameras tell themselves. */
  bookmarks: boolean;
  /** Only those that are called like this. */
  texts: string[];
  troubles: boolean;
  daily: boolean;
  dailyAt: string;
}

/** What nobody guesses: with ntfy, the topic is the only thing that keeps others out. */
export function secretTopic(random: Uint8Array): string {
  const LETTERS = "abcdefghijkmnpqrstuvwxyz23456789";
  return `ninelives-${[...random].map((b) => LETTERS[b % LETTERS.length]).join("")}`;
}

export const formOfRule = (r?: Rule): RuleForm => ({
  name: r?.name ?? "",
  format: r?.format ?? "ntfy",
  url: "",
  token: "",
  events: r?.events ?? true,
  cameras: r?.cameras ?? [],
  groups: r?.groups ?? [],
  objects: r ? (r.objects ?? []) : ["person"],
  zones: r?.zones ?? [],
  cameFrom: r?.came_from ?? [],
  fast: r?.min_kmh ? String(r.min_kmh) : "",
  when: r?.when ?? "always",
  hours: Boolean(r?.from && r.to),
  from: r?.from ?? "22:00",
  to: r?.to ?? "06:00",
  checked: r?.checked ?? true,
  pause: String((r?.pause_s ?? 60) / 60),
  picture: r?.picture ?? true,
  alarm: r?.alarm ?? false,
  bookmarks: r?.bookmarks ?? false,
  texts: r?.bookmark_texts ?? [],
  troubles: r?.troubles ?? !r,
  daily: Boolean(r?.daily),
  dailyAt: r?.daily ?? "07:00",
});

/** People in the house while nobody should be there: what most want an alarm for. */
export const formOfAlarm = (): RuleForm => ({ ...formOfRule(), name: "Alarm", when: "away", alarm: true, troubles: false });

/** Its cameras or its group were removed, so it stays silent. */
export const isAboutNothing = (r: Rule, cameras: { name: string; groups: string[] }[]): boolean =>
  Boolean(r.cameras?.length || r.groups?.length) && !cameras.some((c) => r.cameras?.includes(c.name) || c.groups.some((g) => r.groups?.includes(g)));

/** The field can be out of sight with something in it. */
const choosesSpeed = (form: RuleForm) => (form.events || form.daily) && form.fast.trim() !== "";
/** Such a rule would stay silent for ever. Nothing chosen means everything. */
const neverFast = (objects: string[]) => objects.length > 0 && !objects.some((o) => (VEHICLES as string[]).includes(o));

export function wrongInRule(form: RuleForm, isNew: boolean): string | undefined {
  if (!form.name.trim()) return "Give it a name, such as the one of the phone.";
  if (isNew && !form.url.trim()) return "Enter the address.";
  if (form.url.trim() && !/^https?:\/\/[^/\s]+/.test(form.url.trim())) return "The address has to begin with https:// or http://.";
  if (!form.events && !form.bookmarks && !form.troubles && !form.daily) return "Choose what it should tell you about.";
  if (form.hours && !(form.from && form.to)) return "Enter both times.";
  if (choosesSpeed(form)) {
    if (!(read(form.fast) >= 1 && read(form.fast) <= 300)) return "The speed must be a number from 1 to 300.";
    if (neverFast(form.objects)) return "Only vehicles have a speed. Choose cars, trucks or others as well, or leave the speed empty.";
  }
  if (form.daily && !form.dailyAt) return "Enter the time for the summary of the day.";
  if (!(read(form.pause) >= 0 && read(form.pause) <= 1440)) return "The pause must be a number of minutes up to 1440.";
  return undefined;
}

/** Everything but what is secret and was not entered. `place` is where this browser is. */
export function patchOfRule(form: RuleForm, place: { web: string; timezone: string }): Patch {
  const patch: Record<string, unknown> = {
    name: form.name.trim(),
    format: form.format,
    events: form.events,
    cameras: form.cameras,
    groups: form.groups.length ? form.groups : null,
    objects: form.objects,
    zones: form.zones,
    came_from: form.zones.length && form.cameFrom.length ? form.cameFrom : null,
    min_kmh: choosesSpeed(form) ? read(form.fast) : null,
    when: form.when === "always" ? null : form.when,
    from: form.hours ? form.from : null,
    to: form.hours ? form.to : null,
    timezone: place.timezone,
    checked: form.checked,
    pause_s: Math.round(read(form.pause) * 60),
    picture: form.picture,
    alarm: form.events && form.alarm ? true : null,
    bookmarks: form.bookmarks,
    bookmark_texts: form.bookmarks && form.texts.length ? form.texts : null,
    troubles: form.troubles,
    daily: form.daily ? form.dailyAt : null,
    web: place.web,
  };
  if (form.url.trim()) patch.url = form.url.trim();
  if (form.token.trim()) patch.token = form.token.trim();
  return patch;
}

/** Only what decides which events are sent, to try it on the past. Nothing if it is not finished. */
export function trialOfRule(form: RuleForm, timezone: string): Patch | undefined {
  const pause = read(form.pause);
  if (!form.events || (form.fast.trim() && !(read(form.fast) >= 1 && read(form.fast) <= 300)) || (form.hours && !(form.from && form.to)) || !(pause >= 0 && pause <= 1440)) return undefined;
  return {
    cameras: form.cameras,
    groups: form.groups,
    objects: form.objects,
    zones: form.zones,
    ...(form.zones.length ? { came_from: form.cameFrom } : {}),
    ...(form.fast.trim() ? { min_kmh: read(form.fast) } : {}),
    ...(form.hours ? { from: form.from, to: form.to } : {}),
    timezone,
    checked: form.checked,
    pause_s: Math.round(pause * 60),
  };
}

/** So many words can be chosen. A program may tell something else each time, such as a temperature. */
const MOST_WORDS = 12;

/** What bookmarks can be chosen by: what cameras are asked to tell, and what was marked last,
 * but not by `people`, because nobody is told about that. */
export function wordsToChoose(chosen: string[], own: string[], marked: Pick<Bookmark, "text" | "source">[], people: string[]): string[] {
  const told = marked.filter((b) => b.text && b.source && !people.includes(b.source)).map((b) => b.text);
  const found = new Map<string, string>();
  for (const word of [...chosen, ...own, ...told]) {
    const plain = word.trim().toLowerCase();
    if (!found.has(plain) && (found.size < MOST_WORDS || chosen.includes(word))) found.set(plain, word);
  }
  return [...found.values()].sort((a, b) => a.localeCompare(b));
}

/** In one line, what a rule does. `titles` are those of cameras. */
export function summary(r: Rule, titles: (name: string) => string, many: (o: ObjectName) => string): string {
  const parts: string[] = [];
  const some = r.cameras?.length ? (r.cameras.length > 3 ? `on ${r.cameras.length} cameras` : `on ${r.cameras.map(titles).join(", ")}`) : "";
  const groups = r.groups?.length ? `in ${r.groups.join(", ")}` : "";
  const cameras = [groups, some].filter(Boolean).join(" and ") || "on all cameras";
  const when = WHEN.find(([name]) => name === r.when && name !== "always")?.[1].toLowerCase() ?? "";
  const hours = r.from && r.to ? `from ${r.from} to ${r.to}` : "";
  const marks = r.bookmark_texts?.length ? r.bookmark_texts.join(", ") : "Programs and cameras";
  const line = (...words: string[]) => parts.push(words.filter(Boolean).join(" "));
  if (r.events ?? true) {
    const what = r.objects?.length ? r.objects.map(many).join(", ") : "Everything that is found";
    line(r.alarm ? "Alarm:" : "", what, r.zones?.length ? [r.came_from?.length ? `from ${r.came_from.join(", ")} to` : "in", r.zones.join(", ")].join(" ") : cameras, r.min_kmh ? `at ${r.min_kmh} km/h or faster` : "", when, hours);
    if (r.bookmarks) line(marks);
  } else if (r.bookmarks) line(marks, cameras, when, hours);
  if (r.daily) {
    // With events it is about the same ones.
    const what = r.events === false && r.objects?.length ? `of ${r.objects.map(many).join(", ")}` : "";
    line("Summary", what, r.events === false && (some || groups) ? cameras : "", `at ${r.daily}`);
  }
  if (r.troubles) parts.push("Failures");
  return parts.join(" · ");
}
