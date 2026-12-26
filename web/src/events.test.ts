import assert from "node:assert/strict";
import { test } from "node:test";
import type { Camera, Found, Overview } from "./api.ts";
import { DAY } from "./time.ts";
import {
  byDay,
  canSumUp,
  choiceAddress,
  choiceQuery,
  cutTo,
  detectionTrouble,
  exemplify,
  glance,
  hasRecording,
  isCompared,
  isEmpty,
  isGoingOn,
  isRanked,
  kindsOf,
  lastNight,
  length,
  markNear,
  markTitle,
  merge,
  missesTrucks,
  nameOf,
  namesOf,
  nearbyQuery,
  parseChoice,
  parseDay,
  periods,
  platesIn,
  similarLink,
  timeText,
  update,
  visits,
  zonesBefore,
  fastest,
  speedText,
} from "./events.ts";

const at = (day: number, h: number, m = 0) => new Date(2026, 11, day, h, m).getTime();
const event = (id: number, start_ms: number, more: Partial<Found> = {}): Found => ({
  id,
  camera: "gate",
  object: "person",
  start_ms,
  last_ms: start_ms + 5000,
  end_ms: start_ms + 5000,
  score: 0.9,
  best_ms: start_ms,
  zones: [],
  description: null,
  recognised: { face: false, person: null, name: null, plate: null, plate_name: null },
  ...more,
});

test("a visit is called after those who were recognised", () => {
  const known = (id: number, more: Partial<Found["recognised"]>) => {
    const e = event(id, at(5, 9, id));
    return { ...e, recognised: { ...e.recognised, ...more } };
  };
  const anna = known(1, { name: "Anna" });
  const ben = known(3, { name: "Ben" });
  const events = [ben, known(2, {}), anna, anna];
  assert.equal(namesOf({ events, best: event(2, 0) }), "Anna, Ben");
  assert.equal(namesOf({ events: [known(2, { face: true }), anna], best: anna }), "Anna, unknown face");
  assert.equal(namesOf({ events: [event(2, 0)], best: event(2, 0) }), "Person");
  const cars = [known(4, { plate: "1AB2345" }), known(5, { plate: "7XY", plate_name: "Our car" })];
  assert.equal(platesIn({ events: cars, best: anna }), "1AB2345");
  assert.equal(nameOf(cars[1] ?? anna), "Our car");
  assert.equal(parseChoice("person=drop").person, undefined);
  assert.equal(parseChoice("person=unknown").person, "unknown");
});

test("somebody can only come from another zone of the same camera", () => {
  const cameras = [{ detect: { zones: ["street", "yard"] } }, { detect: { zones: ["cellar"] } }, { detect: null }];
  assert.deepEqual(zonesBefore(cameras, ["yard"]), ["street"]);
  assert.deepEqual(zonesBefore(cameras, []), []);
  assert.equal(parseChoice("from=street").from, undefined);
  assert.equal(choiceQuery({ objects: [], cameras: [], zone: "yard", from: "street" }, 0), "zone=yard&came_from=street");
});

test("a choice survives the address", () => {
  const choice = {
    objects: ["person" as const, "dog" as const],
    cameras: ["gate", "yard"],
    zone: "back yard",
    from: "street",
    day: at(5, 0),
    until: at(7, 0),
    hours: [22 * 60, 6 * 60 + 30] as [number, number],
    during: undefined,
    long: 10,
    fast: 50,
    text: "café & dog",
    like: [7, 9],
    unlike: [8],
    spot: "gate@1700",
    sure: true,
    person: "3",
    plate: "1AB",
  };
  const address = choiceAddress(choice);
  assert.equal(
    address,
    "?text=caf%C3%A9+%26+dog&spot=gate@1700&like=7,9&unlike=8&object=person,dog&camera=gate,yard&zone=back+yard&from=street&day=2026-12-05&until=2026-12-07&hours=22:00-06:30&long=10&fast=50&sure=1&person=3&plate=1AB",
  );
  assert.deepEqual(parseChoice(address.slice(1)), choice);
  assert.equal(choiceAddress({ objects: [], cameras: [] }), "");
});

test("similar events are asked for by the number of one", () => {
  assert.equal(similarLink(event(12, 0, { object: "dog" })), "#events?like=12&object=dog");
  const choice = parseChoice("like=12&object=dog");
  assert.deepEqual([choice.like, isRanked(choice), choiceQuery(choice, 0)], [[12], true, "like=12&object=dog"]);
  // A description that is typed then counts instead.
  assert.equal(choiceQuery({ ...choice, text: "brown dog" }, 0), "text=brown+dog&object=dog");
  assert.deepEqual([parseChoice("like=-3").like, parseChoice("like=x").like, isRanked(parseChoice("object=dog"))], [undefined, undefined, false]);
});

test("examples are added, changed and taken back", () => {
  const start = parseChoice("like=12&object=dog");
  const two = exemplify(start, 13, true);
  assert.deepEqual([two.like, two.unlike], [[12, 13], undefined]);
  const not = exemplify(exemplify(two, 14, false), 13, false);
  assert.deepEqual([not.like, not.unlike], [[12], [14, 13]]);
  assert.equal(choiceQuery(not, 0), "like=12&unlike=14,13&object=dog");
  const none = exemplify(exemplify(exemplify(not, 12), 13), 14);
  assert.deepEqual([none.like, none.unlike, isCompared(none)], [undefined, undefined, false]);
  // A drawn picture needs no event.
  assert.ok(isCompared(parseChoice("spot=gate@1700")) && isRanked(parseChoice("spot=gate@1700")));
  assert.equal(choiceQuery(parseChoice("spot=gate@1700&unlike=3"), 0), "spot=gate@1700&unlike=3");
  assert.equal(parseChoice("spot=../x").spot, undefined);
  assert.deepEqual(parseChoice("like=3,x,3,4").like, [3, 4]);
});

test("what happened around the examples is asked for without them", () => {
  const choice = parseChoice("like=12&unlike=3&object=dog&camera=gate");
  assert.equal(nearbyQuery(choice, [[1_000_000, 1_010_000.5]]), "object=dog&camera=gate&periods=700000-1310001");
});

test("nonsense in the address is ignored", () => {
  const nothing = parseChoice("");
  assert.deepEqual([nothing.objects, nothing.cameras, nothing.day, nothing.hours], [[], [], undefined, undefined]);
  const nonsense = "object=ghost,toString&day=soon&camera=&text=+&hours=25:00-6&long=-3&until=x";
  assert.deepEqual(parseChoice(nonsense), nothing);
  assert.equal(parseChoice("hours=8:00-8:00").hours, undefined);
  const turned = parseChoice("day=2026-12-07&until=2026-12-05");
  assert.deepEqual([turned.day, turned.until], [at(5, 0), at(7, 0)]);
});

test("a year that is still being typed is not a date", () => {
  for (const text of ["0002-12-22", "0202-12-22", "", "2026-12"]) assert.equal(parseDay(text), undefined);
  assert.equal(parseDay("2026-12-22"), at(22, 0));
});

test("days go to the server as local midnights", () => {
  const values = new URLSearchParams(choiceQuery({ objects: ["car"], cameras: [], day: at(5, 13), long: 5 }, at(9, 1)));
  assert.equal(values.get("periods"), `${at(5, 0)}-${at(6, 0)}`);
  assert.deepEqual([values.get("object"), values.get("min_ms"), values.has("day")], ["car", "5000", false]);
  assert.deepEqual(periods({ objects: [], cameras: [], day: at(5, 1), until: at(7, 1) }, at(9, 1)), [[at(5, 0), at(8, 0)]]);
});

test("a night belongs to the day it begins", () => {
  const nights = { objects: [], cameras: [], day: at(5, 0), until: at(6, 0), hours: [1320, 360] as [number, number] };
  assert.deepEqual(periods(nights, at(9, 1)), [
    [at(5, 22), at(6, 6)],
    [at(6, 22), at(7, 6)],
  ]);
  const noon = { objects: [], cameras: [], hours: [720, 780] as [number, number] };
  const all = periods(noon, at(22, 9));
  assert.deepEqual([all.length, all.at(-1)], [31, [at(22, 12), at(22, 13)]]);
  assert.equal(periods({ ...noon, day: 0 }, at(22, 9)).length <= 62, true);
  const last = { objects: [], cameras: [], ...lastNight(at(22, 9)) };
  assert.deepEqual(periods(last, at(22, 9)), [[at(21, 22), at(22, 6)]]);
  assert.equal(timeText(last, at(22, 9)), "Yesterday, 22:00–06:00");
  assert.equal(timeText({ ...nights, until: at(22, 0), hours: undefined }, at(22, 9)), "Sat, Dec 5 to today");
});

test("more nights than can be searched are not hidden", () => {
  const long = parseChoice("day=2026-01-01&until=2026-12-01&hours=22:00-06:00");
  const times = periods(long, at(22, 9));
  assert.equal(times.length, 62);
  assert.equal(new Date(cutTo(long) ?? 0).toDateString(), new Date(times[0]?.[0] ?? 0).toDateString());
  assert.equal(cutTo(parseChoice("day=2026-12-01&until=2026-12-05&hours=22:00-06:00")), undefined);
  assert.equal(cutTo(parseChoice("day=2026-01-01&until=2026-12-05")), undefined);
});

test("an hour that does not exist finds nothing instead of everything", () => {
  // Only meaningful with TZ=Europe/Prague.
  const spring = parseChoice("day=2026-03-29&hours=02:00-03:00");
  assert.equal(isEmpty(spring, at(22, 9)), periods(spring, at(22, 9)).length === 0);
  assert.equal(isEmpty(parseChoice("object=dog"), at(22, 9)), false);
});

test("news replace what is known and stay sorted", () => {
  const known = [event(2, 2000), event(1, 1000, { end_ms: null })];
  const merged = merge(known, [event(3, 3000), event(1, 1000)]);
  assert.deepEqual(merged.map((e) => [e.id, e.end_ms]), [[3, 8000], [2, 7000], [1, 6000]]);
});

test("new events wait until they are asked for", () => {
  const shown = [event(2, 2000, { end_ms: null }), event(1, 1000)];
  const page = [event(4, 4000), event(2, 2000), event(3, 1500), event(1, 1000), event(0, 10)];
  const result = update(shown, { events: page, next: "10-0" });
  assert.deepEqual(result.shown.map((e) => [e.id, e.end_ms]), [[2, 7000], [1, 6000]]);
  assert.deepEqual(result.waiting.map((e) => e.id), [4, 3]);
  assert.deepEqual(update([], { events: shown, next: null }), { shown, waiting: [], hole: false });
});

test("an event that does not fit any more disappears", () => {
  const shown = [event(3, 3000), event(2, 2000), event(1, 1000)];
  const page = [event(3, 3000), event(1, 1000)];
  assert.deepEqual(update(shown, { events: page, next: null }).shown, page);
  // Nobody knows about those that are older than the page.
  assert.deepEqual(update(shown, { events: [event(3, 3000)], next: "3000-3" }).shown, shown);
});

test("many new events do not throw away what is shown", () => {
  const shown = [event(2, 2000), event(1, 1000)];
  const page = [event(9, 9000), event(8, 8000)];
  assert.deepEqual(update(shown, { events: page, next: "8000-8" }), { shown, waiting: page, hole: true });
});

test("events that follow closely are one visit", () => {
  const minute = 60_000;
  const list = [
    event(6, 20 * minute),
    event(5, 11 * minute, { camera: "yard" }),
    event(4, 11 * minute),
    event(3, 10 * minute, { object: "dog" }),
    event(2, 10 * minute, { score: 0.95 }),
    event(1, 5 * minute),
  ];
  const ids = (apart?: Set<number>) => visits(list, apart).map((v) => v.events.map((e) => e.id));
  assert.deepEqual(ids(), [[6], [5], [4, 2], [3], [1]]);
  assert.equal(visits(list)[2]?.best.id, 2);
  assert.deepEqual(ids(new Set([4, 2])), [[6], [5], [4], [3], [2], [1]]);
});

test("events are grouped by local days", () => {
  const list = [event(4, at(22, 0, 5)), event(3, at(21, 23, 55)), event(2, at(21, 1)), event(1, at(3, 1))];
  const days = byDay(list, at(22, 9));
  assert.deepEqual(days.map((d) => [d.title, d.events.length]), [["Today", 1], ["Yesterday", 2], ["December 3", 1]]);
});

test("an event nobody ended does not last forever", () => {
  const e = event(1, 0, { end_ms: null, last_ms: 10_000 });
  assert.equal(isGoingOn(e, 60_000), true);
  assert.equal(isGoingOn(e, 200_000), false);
  assert.equal(isGoingOn({ ...e, end_ms: 10_000 }, 11_000), false);
});

test("lengths are short to read", () => {
  assert.deepEqual([200, 14_400, 90_000, 5_400_000].map(length), ["1 s", "14 s", "2 min", "1.5 h"]);
});

test("old events have no recording any more", () => {
  assert.equal(hasRecording(event(1, 1000), 500), true);
  assert.equal(hasRecording(event(1, 1000), 9000), false);
  assert.equal(hasRecording(event(1, 1000), null), false);
});

test("trouble with the detection is told, unless it was never set up", () => {
  const camera = { title: "Gate", state: "recording", detect: { state: "running", error: null, zones: [] } };
  const overview = (analyzer: Overview["analyzer"], error: string | null = null) =>
    ({ analyzer, cameras: [{ ...camera, detect: { ...camera.detect, error } } as unknown as Camera] }) as unknown as Overview;
  const fine = { running: true, seen_ms: at(22, 8), error: null, search: true, search_waiting: 0, describe: null, faces: false, plates: false };
  assert.equal(detectionTrouble(overview(null), at(22, 9)), "");
  assert.equal(detectionTrouble(overview({ ...fine, running: false, seen_ms: 0 }), at(22, 9)), "");
  assert.equal(detectionTrouble(overview(fine), at(22, 9)), "");
  assert.match(detectionTrouble(overview({ ...fine, running: false }), at(22, 9)), /stopped at 08:00/);
  assert.match(detectionTrouble(overview({ ...fine, error: "no graphics card" }), at(22, 9)), /no graphics card/);
  assert.match(detectionTrouble(overview(fine, "AV1 is not supported"), at(22, 9)), /on Gate: AV1/);
});

test("a click near a mark finds the beginning of the event", () => {
  const mark = (from_ms: number, count = 1) => ({ from_ms, to_ms: from_ms + 5000, count, objects: ["person" as const], sure: true });
  const list = [mark(10_000), mark(17_000), mark(30_000, 4)];
  assert.equal(markNear(list, 16_500, 1000), 17_000);
  assert.equal(markNear(list, 9_500, 1000), 10_000);
  assert.equal(markNear(list, 14_000, 1000), 10_000);
  assert.equal(markNear(list, 5000, 1000), undefined);
  assert.equal(markNear(list, 30_500, 1000), 30_000);
  assert.equal(markNear(list, 34_000, 1000), undefined, "several events, so the place itself");
});

test("marks say what was seen", () => {
  const mark = { from_ms: 0, to_ms: 1, count: 3, objects: ["person" as const, "dog" as const], sure: true };
  assert.equal(markTitle(mark), "Person and dog, 3 events");
  assert.equal(markTitle({ ...mark, count: 1, objects: ["cat"], sure: false }), "Cat?");
});

test("a doubtful event says so and can be left out", () => {
  const e = event(1, 0);
  assert.equal(nameOf(e), "Person");
  assert.equal(nameOf({ ...e, description: { text: "A man.", confirmed: true } }), "Person");
  assert.equal(nameOf({ ...e, description: { text: "A bush.", confirmed: false } }), "Person?");
  const choice = parseChoice("sure=1&object=dog");
  assert.equal(choice.sure, true);
  assert.equal(choiceAddress(choice), "?object=dog&sure=1");
  assert.equal(choiceQuery(choice, 0), "object=dog&hide_doubtful=true");
});

test("a glance shows the best moment of a long event and all of a short one", () => {
  const start = at(22, 10);
  const long = event(1, start, { last_ms: start + 600_000, best_ms: start + 300_000 });
  assert.deepEqual(glance(long, at(22, 12)), [start + 296_000, start + 304_000]);
  assert.deepEqual(glance(event(2, start), at(22, 12)), [start - 1000, start + 6000]);
  // The best picture is at the very end.
  assert.deepEqual(glance({ ...long, best_ms: long.last_ms }, at(22, 12)), [long.last_ms - 7000, long.last_ms + 1000]);
  // What has not been recorded yet cannot be shown, but nothing is empty.
  const [from, to] = glance(event(3, start), start + 100);
  assert.ok(from < to && to <= start + 100);
});

test("an exact time can be shown until a day is chosen", () => {
  const [from, to] = [1_798_000_000_000, 1_798_030_000_000];
  const choice = parseChoice(`during=${from}-${to}`);
  assert.deepEqual(choice.during, [from, to]);
  assert.equal(choiceAddress(choice), `?during=${from}-${to}`);
  assert.equal(choiceQuery(choice, to), `periods=${from}-${to}`);
  assert.equal(parseChoice(`during=${from}-${to}&day=2026-12-01`).during, undefined);
  for (const wrong of [`${to}-${from}`, "1-2", "x"]) assert.equal(parseChoice(`during=${wrong}`).during, undefined);
});

test("only kinds that a camera looks for are offered, and what is chosen", () => {
  const camera = (objects?: string[]) => ({ detect: objects ? { objects } : null }) as unknown as Camera;
  const names = (cameras: Camera[], chosen?: "bear"[]) => kindsOf({ cameras }, chosen).map(([name]) => name);
  assert.deepEqual(names([camera(["car", "person"]), camera(["bird", "car"]), camera()]), ["person", "car", "bird"]);
  assert.deepEqual(names([camera(["person"])], ["bear"]), ["person", "bear"]);
  // Without detection there may still be older events.
  assert.equal(names([camera()]).length, 13);
});

test("who looks for cars only is told about trucks", () => {
  assert.ok(missesTrucks(["person", "car"]));
  assert.ok(!missesTrucks(["car", "truck"]) && !missesTrucks(["person"]));
});

test("only a time that is not too long is summed up", () => {
  const now = at(22, 8);
  const can = (address: string) => canSumUp(parseChoice(address), now);
  assert.ok(!can(""), "all of it is too much");
  assert.ok(!can("?camera=yard"));
  const day = choiceAddress({ objects: [], cameras: ["yard"], day: now });
  assert.ok(can(day));
  assert.ok(!can(`${day}&text=red`), "the closest are shown first");
  const days = (n: number) => can(choiceAddress({ objects: [], cameras: [], day: now - (n - 1) * DAY, until: now }));
  assert.ok(days(7));
  assert.ok(!days(9));
  assert.ok(!can(choiceAddress({ objects: [], cameras: [], hours: [22 * 60, 6 * 60] })), "a month of nights");
  assert.ok(can(choiceAddress({ objects: [], cameras: [], during: [now - DAY, now] })));
});

test("fast vehicles can be chosen", () => {
  const choice = parseChoice("object=car&fast=50");
  assert.equal(choice.fast, 50);
  assert.equal(choiceAddress(choice), "?object=car&fast=50");
  assert.equal(choiceQuery(choice, 0), "object=car&min_kmh=50");
  assert.deepEqual(["fast=x", "fast=-3", "fast=0"].map((a) => parseChoice(a).fast), [undefined, undefined, undefined]);
  assert.equal(speedText({ speed: { kmh: 51.6, zone: "Road" } }), "52 km/h");
  assert.equal(speedText({ speed: null }), "");
  const drove = [30, undefined, 80, 50].map((kmh) => ({ speed: kmh ? { kmh, zone: "Road" } : null }));
  assert.equal(fastest(drove)?.speed?.kmh, 80);
  assert.equal(fastest([{ speed: null }]), undefined);
});
