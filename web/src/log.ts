/** Who has done what: how an entry is told, without a browser. */

import { clock, dayName, fullDay, moment, startOfDay } from "./time.ts";

export type Deed = "login" | "refused" | "live" | "watched" | "saved" | "changed";

export interface Entry {
  id: number;
  start_ms: number;
  last_ms: number;
  times: number;
  /** `null` if nobody has to log in, or if the name is not known here. */
  who: string | null;
  /** It was another program with a key. */
  program: boolean;
  device: string | null;
  kind: Deed;
  /** What was changed, as the interface calls it. */
  what: string;
  about: string;
  cameras: string[];
  from_ms: number | null;
  to_ms: number | null;
}
export interface LogPage {
  entries: Entry[];
  more: boolean;
  /** How long entries are kept. With 0 nothing is noted. */
  days: number;
}

export const KINDS: [name: string, title: string, deeds: Deed[]][] = [
  ["all", "Everything", []],
  ["logins", "Logins", ["login", "refused"]],
  ["watched", "Watched", ["live", "watched"]],
  ["saved", "Downloaded", ["saved"]],
  ["changed", "Changed", ["changed"]],
];

/** `@` is the name of what it was done to, `#` the camera. A test looks that nothing is missing. */
export const CHANGES: Record<string, string> = {
  "POST settings/cameras": "Added the camera #",
  "PATCH settings/cameras/{camera}": "Changed the camera #: @",
  "DELETE settings/cameras/{camera}": "Removed the camera #",
  "PATCH settings": "Changed the settings: @",
  "PUT settings/users/{name}": "Set the login of @",
  "PUT settings/users/{name}/code": "A code from the phone is needed for the login of @",
  "DELETE settings/users/{name}/code": "No code is needed any more for the login of @",
  "DELETE settings/users/{name}": "Removed the login of @",
  "DELETE settings/users/{name}/passkeys": "Removed all passkeys of @",
  "POST passkeys": "Added the passkey @",
  "DELETE passkeys/{id}": "Removed the passkey @",
  "POST settings/keys": "Made a key for the program @",
  "DELETE settings/keys/{name}": "Removed the key of the program @",
  "POST settings/messages": "Added the messages @",
  "PATCH settings/messages/{name}": "Changed the messages @",
  "DELETE settings/messages/{name}": "Removed the messages @",
  "PUT settings/home": "Changed how home and away are told apart",
  "POST settings/home/phones": "Added the phone @",
  "DELETE settings/home/phones/{name}": "Removed the phone @",
  "POST settings/update": "Started the update to @",
  "PUT settings/order": "Changed the order of the cameras",
  "PUT settings/groups": "Changed the groups of cameras",
  "POST settings/frigate": "Took over from Frigate: @",
  "POST cameras/{camera}/turn": "Turned the camera #",
  "POST cameras/{camera}/view": "Said that the view of # is right",
  "DELETE events/{id}/face.jpg": "Said that a face is of no use",
  "POST people": "Added the person @",
  "PATCH people/{id}": "Renamed a person to @",
  "DELETE people/{id}": "Removed the person @",
  "POST people/{id}/face": "Gave a face a name",
  "POST people/{id}/picture": "Added a picture of a person",
  "DELETE faces/{id}": "Removed a picture of a person or a pet",
  "PUT plates/{text}": "Named the plate @",
  "DELETE plates/{text}": "Forgot the plate @",
  "DELETE bookmarks/{id}": "Deleted the bookmark @ of #",
  "PUT mode": "Changed whether messages are sent",
  "POST exports": "Exported @ from #",
  "POST exports/{id}/link": "Made a link to the export @ of #",
  "DELETE exports/{id}/link": "Ended the link to the export @ of #",
  "PATCH exports/{id}": "Renamed an export of # to @",
  "DELETE exports/{id}": "Deleted the export @ of #",
};

export const whoOf = (e: Entry): string => e.who ?? (e.kind === "refused" ? "Unknown name" : e.what === "link" ? "With a link" : "Somebody");

const MODES: Record<string, string> = {
  away: "Switched to Away",
  home: "Switched to Home",
  paused: "Paused messages about events",
  resumed: "Ended the pause of messages",
};

function list(names: string[]): string {
  if (names.length > 4) return `${names.slice(0, 3).join(", ")} and ${names.length - 3} more`;
  return names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : (names[0] ?? "");
}

export function deedOf(e: Entry, title: (camera: string) => string): string {
  const cameras = list(e.cameras.map(title));
  const file = e.about ? `the export ${e.about}` : "an export";
  switch (e.kind) {
    case "login":
      return e.what === "passkey" ? "Logged in with a passkey" : "Logged in";
    case "refused":
      return (
        { code: "Right password, but a wrong code from the phone", "no code": "Right password, but no code from the phone", passkey: "A passkey that does not fit" }[e.what] ??
        "Wrong name or password"
      );
    case "live":
      return `Watched live: ${cameras}`;
    case "watched":
      return e.what ? `Watched ${file} of ${cameras}` : `Watched recordings: ${cameras}`;
    case "saved":
      return `Downloaded ${e.what ? file : "a recording"} of ${cameras}`;
  }
  const words = CHANGES[e.what];
  if (!words) return `Changed something: ${[e.what, e.about].filter(Boolean).join(" ")}`;
  let { about } = e;
  if (e.what === "PUT mode") return e.about.split(", ").map((m) => MODES[m] ?? words).join(". ");
  // Names of settings, "detect.min_score".
  if (e.what === "PATCH settings" || e.what === "PATCH settings/cameras/{camera}") about = about.replace(/[._]/g, " ");
  // In one go, because a name can contain anything.
  return words.replace(/(: | )?@|#/g, (sign, before = "") => (sign === "#" ? cameras : about && before + about));
}

/** "14:30 – 15:10 · 3 times · 192.168.1.20" */
export function detailsOf(e: Entry): string {
  const watched = e.kind === "live" || e.kind === "watched";
  const same = clock(e.start_ms, false) === clock(e.last_ms, false) && startOfDay(e.start_ms) === startOfDay(e.last_ms);
  const next = startOfDay(e.start_ms) === startOfDay(e.last_ms) ? "" : `${fullDay(e.last_ms)} `;
  const saved = e.from_ms === null || e.to_ms === null ? "" : `recorded ${moment(e.from_ms, e.start_ms)} – ${clock(e.to_ms, false)}`;
  return [
    clock(e.start_ms, false) + (same ? "" : ` – ${next}${clock(e.last_ms, false)}`),
    !watched && e.kind !== "saved" && e.times > 1 && `${e.times} times`,
    saved,
    e.program && "program",
    e.device,
  ]
    .filter(Boolean)
    .join(" · ");
}

export function byDay(entries: Entry[], now: number): { day: string; list: Entry[] }[] {
  const days: { start: number; day: string; list: Entry[] }[] = [];
  for (const e of entries) {
    const start = startOfDay(e.start_ms);
    // One that took long may come after one of the next day.
    const same = days.find((d) => d.start === start);
    if (same) same.list.push(e);
    else days.push({ start, day: start === startOfDay(now) ? "Today" : start === startOfDay(now, -1) ? "Yesterday" : dayName(start, now), list: [e] });
  }
  return days;
}
