import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { byDay, CHANGES, deedOf, detailsOf, type Entry, whoOf } from "./log.ts";

const at = (h: number, min = 0, day = 25) => new Date(2026, 11, day, h, min).getTime();
const entry = (more: Partial<Entry>): Entry => ({
  id: 1,
  start_ms: at(14, 30),
  last_ms: at(14, 30),
  times: 1,
  who: "eva",
  program: false,
  device: "192.168.1.20",
  kind: "changed",
  what: "",
  about: "",
  cameras: [],
  from_ms: null,
  to_ms: null,
  ...more,
});
const title = (camera: string) => (camera === "gate" ? "Front gate" : camera);
const told = (more: Partial<Entry>) => deedOf(entry(more), title);

test("an entry is one sentence", () => {
  assert.equal(told({ kind: "login" }), "Logged in");
  assert.equal(told({ kind: "refused" }), "Wrong name or password");
  assert.match(told({ kind: "refused", what: "code" }), /Right password, but a wrong code/);
  assert.equal(told({ kind: "live", cameras: ["gate"] }), "Watched live: Front gate");
  assert.equal(told({ kind: "watched", cameras: ["gate", "yard"] }), "Watched recordings: Front gate and yard");
  assert.equal(told({ kind: "live", cameras: ["a", "b", "c", "d", "e"] }), "Watched live: a, b, c and 2 more");
  assert.equal(told({ kind: "saved", cameras: ["gate"], from_ms: 1, to_ms: 2 }), "Downloaded a recording of Front gate");
  assert.equal(told({ kind: "saved", what: "export", cameras: ["gate"], about: "Parcel" }), "Downloaded the export Parcel of Front gate");
  assert.equal(told({ kind: "saved", what: "link", cameras: ["gate"] }), "Downloaded an export of Front gate");
  assert.equal(told({ kind: "watched", what: "link", cameras: ["gate"], about: "Parcel" }), "Watched the export Parcel of Front gate");
  assert.match(told({ kind: "refused", what: "no code" }), /Right password, but no code/);
  assert.equal(told({ what: "PUT mode", about: "paused" }), "Paused messages about events");
  assert.equal(told({ what: "PUT mode", about: "home, resumed" }), "Switched to Home. Ended the pause of messages");
  assert.equal(told({ what: "PATCH settings/cameras/{camera}", cameras: ["gate"], about: "password, detect.min_score" }), "Changed the camera Front gate: password, detect min score");
  assert.equal(told({ what: "PUT mode", about: "away" }), "Switched to Away");
  assert.equal(told({ what: "DELETE exports/{id}", cameras: ["gate"] }), "Deleted the export of Front gate");
  // A name may look like a place for something else.
  assert.equal(told({ what: "POST people", about: "$& #1" }), "Added the person $& #1");
  assert.equal(told({ what: "POST something/new", about: "x" }), "Changed something: POST something/new x");
  assert.equal(whoOf(entry({ who: null, kind: "refused" })), "Unknown name");
  assert.equal(whoOf(entry({ who: null, kind: "watched", what: "link" })), "With a link");
});

test("it is told when, how often and from where", () => {
  assert.equal(detailsOf(entry({})), "14:30 · 192.168.1.20");
  assert.equal(detailsOf(entry({ kind: "refused", times: 40, last_ms: at(14, 50) })), "14:30 – 14:50 · 40 times · 192.168.1.20");
  assert.equal(detailsOf(entry({ kind: "watched", times: 9, last_ms: at(15), device: null })), "14:30 – 15:00");
  assert.equal(detailsOf(entry({ program: true, device: null })), "14:30 · program");
});

test("entries are listed by day", () => {
  const list = [entry({}), entry({ start_ms: at(23, 0, 24) }), entry({ start_ms: at(1, 0, 24) })];
  assert.deepEqual(byDay(list, at(20)).map(({ day, list }) => [day, list.length]), [["Today", 1], ["Yesterday", 2]]);
});

test("there are words for everything that can be changed", () => {
  const source = (name: string) => readFileSync(new URL(`../../crates/api/src/${name}.rs`, import.meta.url), "utf8");
  const quiet = [...source("log").split("const NO_CHANGE")[1]!.split("];")[0]!.matchAll(/"(\/api\/[^"]+)"/g)].map((m) => m[1]);
  assert.ok(quiet.length > 5);
  const [, routes] = source("lib").split("let router = Router::new()");
  const can = new Set<string>();
  for (const route of routes!.split(".with_state(")[0]!.split(".route(").slice(1)) {
    const path = /"([^"]+)"/.exec(route)?.[1] ?? "";
    if (quiet.includes(path)) continue;
    for (const [, method] of route.matchAll(/\b(post|put|patch|delete)\(/g)) can.add(`${method!.toUpperCase()} ${path.replace("/api/", "")}`);
  }
  assert.deepEqual([...can].sort(), Object.keys(CHANGES).sort());
});

test("a day is one group, also if entries are not quite in order", () => {
  const list = [entry({ start_ms: at(0, 1) }), entry({ start_ms: at(23, 59, 24) }), entry({ start_ms: at(0, 0) }), entry({ start_ms: at(23, 58, 24) })];
  assert.deepEqual(byDay(list, at(12)).map((d) => [d.day, d.list.length]), [["Today", 2], ["Yesterday", 2]]);
});
