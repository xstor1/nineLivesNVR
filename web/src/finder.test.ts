import assert from "node:assert/strict";
import { test } from "node:test";
import type { Camera } from "./api.ts";
import { type Around, eventsIn, matching, momentIn, namedIn, suggestions } from "./finder.ts";

const at = (day: number, h: number, m = 0) => new Date(2026, 11, day, h, m).getTime();
const now = at(22, 12);
const camera = (name: string, title: string, ...groups: string[]) => ({ name, title, groups }) as Camera;
const around: Around = {
  cameras: [camera("gate", "Main gate", "Outside"), camera("yard", "Dvůr", "Outside"), camera("hall", "Hallway", "Inside")],
  people: [],
  pages: [
    { title: "Storage", kind: "Page", href: "#storage" },
    { title: "Notifications", kind: "Settings", href: "#settings/notifications", words: "mqtt messages" },
  ],
  now,
  search: true,
  detected: true,
};
const hrefs = (text: string, more: Partial<Around> = {}) => suggestions(text, { ...around, ...more }).map((e) => e.href);

test("cameras are found by the beginning of a word, their group or number, and without accents", () => {
  assert.equal(hrefs("gate")[0], "#camera/gate");
  assert.equal(hrefs("dvur")[0], "#camera/yard");
  assert.deepEqual(hrefs("inside", { search: false }), ["#camera/hall"]);
  assert.deepEqual(hrefs("3", { search: false }), ["#camera/hall"]);
});

test("pages are found by their name and by what is on them", () => {
  assert.equal(hrefs("stor")[0], "#storage");
  assert.equal(hrefs("mqtt")[0], "#settings/notifications");
  assert.deepEqual(matching(around.pages, "nothing like that"), []);
});

test("a time leads to the recording, today or yesterday", () => {
  assert.deepEqual(momentIn("9:05", now), { ms: at(22, 9, 5), rest: "" });
  assert.deepEqual(momentIn("14.30", now), { ms: at(21, 14, 30), rest: "" });
  assert.deepEqual(momentIn("Main gate yesterday at 9:05", now), { ms: at(21, 9, 5), rest: "main gate" });
  // Nobody has recorded the future, and a number alone is not a time.
  assert.equal(momentIn("today 14:30", now), undefined);
  assert.equal(momentIn("1430", now), undefined);
  assert.equal(momentIn("99:99", now), undefined);
});

test("the open camera is the first one that a time is offered for", () => {
  assert.equal(hrefs("9:05", { camera: "hall" })[0], `#camera/hall/${at(22, 9, 5)}`);
  assert.deepEqual(hrefs("hall 9:05"), [`#camera/hall/${at(22, 9, 5)}`]);
});

test("plain words choose events", () => {
  assert.deepEqual(eventsIn("people and dogs", now)?.objects, ["person", "dog"]);
  assert.equal(hrefs("people last night")[0], "#events?object=person&day=2026-12-21&hours=22:00-06:00");
  assert.equal(hrefs("yesterday")[0], "#events?day=2026-12-21");
  assert.equal(eventsIn("people with hats", now), undefined);
  assert.equal(eventsIn("events", now), undefined);
});

test("everything else is searched in the pictures, if that is possible", () => {
  assert.deepEqual(hrefs("man with a red bag"), ["#events?text=man+with+a+red+bag"]);
  assert.deepEqual(hrefs("man with a red bag", { search: false }), []);
  assert.deepEqual(hrefs("cats", { detected: false }), []);
});

test("without words there is a list of everything", () => {
  assert.equal(hrefs("  ").length, 5);
});

const person = (id: number, name: string, pet = false) => ({ id, name, pet, pictures: [] });
const people = [person(1, "Zoë"), person(2, "Anna Nová"), person(3, "Red", true), person(4, "White Paw", true), person(5, "Anna Stará")];
const named = (text: string) => {
  const found = namedIn(text, { ...around, people });
  return found && [found.person.id, JSON.parse(JSON.stringify(found.change))];
};

test("a name finds who was recognised, without accents and with a time or a place", () => {
  assert.deepEqual(named("zoe"), [1, { person: "1" }]);
  assert.deepEqual(named("  ZOË, "), [1, { person: "1" }]);
  assert.deepEqual(named("yesterday Zoe")?.[1], { person: "1", day: at(21, 0) });
  assert.deepEqual(named("zoe last night")?.[1].hours, [22 * 60, 6 * 60]);
  assert.deepEqual(named("Zoe at the main gate")?.[1], { person: "1", cameras: ["gate"] });
  assert.deepEqual(named("zoe outside today")?.[1], { person: "1", cameras: ["gate", "yard"], day: at(22, 0) });
  assert.deepEqual(named("Zoe with a Red bag")?.[1], { person: "1", text: "Red bag" });
});

test("only a name that comes first is one, and a part of it only if nothing else can be meant", () => {
  assert.equal(named("man with a red bag"), undefined);
  assert.equal(named("zoes"), undefined);
  assert.equal(named(""), undefined);
  assert.equal(named("yesterday"), undefined);
  assert.equal(named("white")?.[0], 4);
  assert.equal(named("white car"), undefined);
  assert.equal(named("anna"), undefined, "there are two");
  assert.equal(named("anna stara")?.[0], 5);
});

test("the field for everything offers people by the beginning of their name", () => {
  const all = (text: string, more = {}) => suggestions(text, { ...around, people, ...more }).map((e) => [e.title, e.kind, e.href]);
  assert.deepEqual(all("zo")[0], ["Zoë", "Person", "#events?person=1"]);
  assert.deepEqual(all("zoe").slice(0, 2), [["Zoë", "Person", "#events?person=1"], ["Pictures of “zoe”", "Search", "#events?text=zoe"]]);
  assert.deepEqual(all("red yesterday")[0], ["Red, yesterday", "Pet", "#events?day=2026-12-21&person=3"]);
  assert.deepEqual(all("zoe red bag")[0], ["Zoë, “red bag”", "Person", "#events?text=red+bag&person=1"]);
  assert.deepEqual(all("zoe red bag", { search: false }), []);
  assert.deepEqual(all("anna").slice(0, 2).map((e) => e[2]), ["#events?person=2", "#events?person=5"]);
  assert.deepEqual(all("zoe", { detected: false }), []);
  // The page needs each of them once, also if somebody is called like an object.
  const cat = all("cat", { people: [person(6, "Cat", true)] }).map((e) => e.join(" "));
  assert.equal(new Set(cat).size, cat.length, cat.join());
});
