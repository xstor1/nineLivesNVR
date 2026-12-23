/** Finding a camera, a page, a moment or events by a few letters. */

import type { Camera } from "./api.ts";
import { type Choice, choiceAddress, lastNight, type ObjectName, OBJECTS, parseChoice } from "./events.ts";
import { moment, parseClock, startOfDay, withClock } from "./time.ts";

export interface Entry {
  title: string;
  /** What it is, shown beside the title. */
  kind: string;
  href: string;
  /** Other words that lead to it. */
  words?: string;
}

/** Without accents, because nobody types them in a hurry. */
export const plain = (text: string): string =>
  text
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase()
    .trim();
const split = (text: string): string[] => plain(text).split(/\s+/).filter(Boolean);

/** Every word has to begin some word of the entry. The title counts more than the rest. */
function fit(entry: Entry, wanted: string[]): number {
  const title = split(entry.title);
  const rest = split(`${entry.kind} ${entry.words ?? ""}`);
  let sum = 0;
  for (const w of wanted) {
    if (title[0]?.startsWith(w)) sum += 4;
    else if (title.some((t) => t.startsWith(w))) sum += 3;
    else if (w.length > 2 && plain(entry.title).includes(w)) sum += 2;
    else if (rest.some((t) => t.startsWith(w))) sum += 1;
    else return 0;
  }
  return sum;
}

export const matching = (entries: Entry[], text: string): Entry[] => {
  const wanted = split(text);
  if (!wanted.length) return entries;
  return entries
    .map((entry) => ({ entry, good: fit(entry, wanted) }))
    .filter((e) => e.good > 0)
    .sort((a, b) => b.good - a.good)
    .map((e) => e.entry);
};

/** "14:30", "yesterday 9:05", "parking 14.30": the moment and the words around it. */
export function momentIn(text: string, now: number): { ms: number; rest: string } | undefined {
  let words = split(text).filter((w) => w !== "at");
  // A plain number may be meant as anything, but with a colon it is a time.
  const clock = words.find((w) => /^\d{1,2}[:.]\d{2}([:.]\d{2})?$/.test(w));
  const time = clock && parseClock(clock);
  if (!time) return undefined;
  words = words.filter((w) => w !== clock);
  const day = words.find((w) => w === "today" || w === "yesterday");
  words = words.filter((w) => w !== day);
  let ms = withClock(startOfDay(now, day === "yesterday" ? -1 : 0), time);
  // What has not come yet today was yesterday.
  if (ms > now && !day) ms = withClock(startOfDay(now, -1), time);
  return ms > now ? undefined : { ms, rest: words.join(" ") };
}

const TIMES: [words: string[], when: (now: number) => Partial<Choice>][] = [
  [["last", "night"], lastNight],
  [["today"], (now) => ({ day: startOfDay(now) })],
  [["yesterday"], (now) => ({ day: startOfDay(now, -1) })],
];

/** "people last night", "cats", "cars yesterday". Nothing if other words are among them. */
export function eventsIn(text: string, now: number): Choice | undefined {
  let words = split(text);
  if (!words.length) return undefined;
  const choice = parseChoice("");
  for (const [phrase, when] of TIMES) {
    if (!phrase.every((w) => words.includes(w))) continue;
    Object.assign(choice, when(now));
    words = words.filter((w) => !phrase.includes(w));
    break;
  }
  for (const word of words) {
    if (word === "events" || word === "and") continue;
    const object = Object.entries(OBJECTS).find(([, names]) => names.some((n) => n.toLowerCase() === word));
    if (!object) return undefined;
    choice.objects.push(object[0] as ObjectName);
  }
  return choiceAddress(choice) ? choice : undefined;
}

export interface Around {
  cameras: Camera[];
  /** The open one comes first. */
  camera?: string;
  pages: Entry[];
  now: number;
  /** Events can be found by a description. */
  search: boolean;
  /** Something is detected at all. */
  detected: boolean;
}
const MOST = 9;

/** What fits to the words, the best first. */
export function suggestions(text: string, { cameras, camera, pages, now, search, detected }: Around): Entry[] {
  const list: Entry[] = cameras.map((c, i) => ({
    title: c.title,
    kind: "Camera",
    href: `#camera/${c.name}`,
    words: `${c.name} ${c.groups.join(" ")} ${i + 1}`,
  }));
  if (!text.trim()) return [...pages, ...list];
  const found: Entry[] = [];
  const when = momentIn(text, now);
  if (when) {
    const at = moment(when.ms, now);
    const open = list.filter((_, i) => cameras[i]?.name === camera);
    const which = when.rest ? matching(list, when.rest) : [...open, ...list.filter((e) => !open.includes(e))];
    found.push(...which.map((e) => ({ title: `${e.title}, ${at}`, kind: "Recording", href: `${e.href}/${when.ms}` })));
  }
  const events = detected ? eventsIn(text, now) : undefined;
  if (events) {
    const what = events.objects.map((o) => OBJECTS[o][1]).join(" and ") || "Events";
    const time = events.hours ? "last night" : events.day === startOfDay(now) ? "today" : events.day ? "yesterday" : "";
    found.push({ title: [what, time].filter(Boolean).join(", "), kind: "Events", href: `#events${choiceAddress(events)}` });
  }
  found.push(...matching([...list, ...pages], text));
  const rest = found.slice(0, search && detected ? MOST - 1 : MOST);
  if (search && detected && !when) {
    const choice = { ...parseChoice(""), text: text.trim() };
    rest.push({ title: `Pictures of “${text.trim()}”`, kind: "Search", href: `#events${choiceAddress(choice)}` });
  }
  return rest;
}
