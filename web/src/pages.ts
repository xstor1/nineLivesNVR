/** What the program has pages for, in the menu and to be found by name. */

import type { Overview } from "./api.ts";
import type { Entry } from "./finder.ts";

export type Item = [name: string, title: string, words: string];

export const SETTINGS = [
  ["recordings", "Recordings", "days keep delete disk copy backup nas webdav"],
  ["detection", "Detection", "objects faces plates sure"],
  ["search", "Search and descriptions", "language model llm"],
  ["notifications", "Notifications", "messages phone ntfy mqtt home assistant"],
  ["people", "Accounts", "users login password keys programs api token"],
  ["login", "Your login", "passkey finger face password account"],
  ["log", "Who did what", "log audit history logins changes watched downloaded"],
  ["browser", "This browser", "dark light colours theme keyboard shortcuts"],
  ["installation", "Installation", "paths version"],
] as const;

/** What also those find in the settings who may only watch. */
export const forEverybody = (part: string): boolean => part === "login" || part === "browser";

/** Where one looks, and where one sets something up. Only what there is on this installation. */
export function menuOf({ analyzer, exports }: Overview, watches: boolean, limited: boolean): { look: Item[]; setup: Item[] } {
  const detected = Boolean(analyzer?.seen_ms);
  const [faces, plates] = [analyzer?.faces ?? false, analyzer?.plates ?? false];
  const people = faces && plates ? "People and plates" : plates ? "Number plates" : "People";
  const some = (list: (Item | false)[]) => list.filter((i) => i !== false);
  return {
    look: some([
      ["home", "Cameras", "live all"],
      detected && ["events", "Events", "people cars animals"],
      detected && ["activity", "Activity", "hours chart"],
      (faces || plates) && ["people", people, "faces names cars"],
      ["bookmarks", "Bookmarks", "marked moments doorbell alarm"],
      exports && ["exports", "Exports", "saved videos downloads"],
    ]),
    setup: some([
      !watches && ["setup", "Camera setup", "add new edit frigate import"],
      !watches && ["zones", "Zones", "areas masks ignore"],
      !limited && ["storage", "Storage", "disk space"],
      !limited && ["system", "System", "processor memory graphics card load"],
      ["settings", "Settings", ""],
    ]),
  };
}

export function pagesOf(overview: Overview, watches: boolean, limited: boolean): Entry[] {
  const { look, setup } = menuOf(overview, watches, limited);
  const pages = [...look, ...setup].map(([name, title, words]) => ({ title, kind: "Page", href: `#${name}`, words }));
  const wall = { title: "Pictures only", kind: "Page", href: "#wall", words: "wall full screen" };
  const together = { title: "Side by side", kind: "Page", href: "#together", words: "several cameras at the same time synchronous" };
  const parts = SETTINGS.filter(([name]) => !watches || forEverybody(name)).map(([name, title, words]) => ({ title, kind: "Settings", href: `#settings/${name}`, words }));
  return [...pages, wall, together, ...parts];
}
