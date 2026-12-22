import assert from "node:assert/strict";
import { test } from "node:test";
import type { Camera, Found, Overview } from "./api.ts";
import {
  byDay,
  choiceAddress,
  choiceQuery,
  detectionTrouble,
  eventNear,
  hasRecording,
  isGoingOn,
  length,
  merge,
  nameOf,
  parseChoice,
  update,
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
  ...more,
});

test("a choice survives the address", () => {
  const choice = { objects: ["person" as const, "dog" as const], camera: "gate", zone: "back yard", day: at(5, 0), text: "café & dog", sure: true };
  const address = choiceAddress(choice);
  assert.equal(address, "?text=caf%C3%A9+%26+dog&object=person,dog&camera=gate&zone=back+yard&day=2026-12-05&sure=1");
  assert.deepEqual(parseChoice(address.slice(1)), choice);
  assert.equal(choiceAddress({ objects: [] }), "");
});

test("nonsense in the address is ignored", () => {
  const nothing = { objects: [], camera: undefined, zone: undefined, day: undefined, text: undefined, sure: undefined };
  assert.deepEqual(parseChoice("object=ghost,toString&day=soon&camera=&text=+"), nothing);
});

test("a day goes to the server as local midnights", () => {
  const values = new URLSearchParams(choiceQuery({ objects: ["car"], day: at(5, 13) }));
  assert.equal(values.get("from"), String(at(5, 0)));
  assert.equal(values.get("to"), String(at(6, 0)));
  assert.equal(values.get("object"), "car");
  assert.equal(values.has("day"), false);
});

test("news replace what is known and stay sorted", () => {
  const known = [event(2, 2000), event(1, 1000, { end_ms: null })];
  const merged = merge(known, [event(3, 3000), event(1, 1000)]);
  assert.deepEqual(merged.map((e) => [e.id, e.end_ms]), [[3, 8000], [2, 7000], [1, 6000]]);
});

test("new events wait until they are asked for", () => {
  const shown = [event(2, 2000, { end_ms: null }), event(1, 1000)];
  const result = update(shown, [event(4, 4000), event(2, 2000), event(3, 1500), event(1, 1000), event(0, 10)]);
  assert.deepEqual(result.shown.map((e) => [e.id, e.end_ms]), [[2, 7000], [1, 6000]]);
  assert.deepEqual(result.waiting.map((e) => e.id), [4, 3]);
  assert.deepEqual(update([], shown), { shown, waiting: [] });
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
  const fine = { running: true, seen_ms: at(22, 8), error: null, search: true, describe: null };
  assert.equal(detectionTrouble(overview(null), at(22, 9)), "");
  assert.equal(detectionTrouble(overview({ ...fine, running: false, seen_ms: 0 }), at(22, 9)), "");
  assert.equal(detectionTrouble(overview(fine), at(22, 9)), "");
  assert.match(detectionTrouble(overview({ ...fine, running: false }), at(22, 9)), /stopped at 08:00/);
  assert.match(detectionTrouble(overview({ ...fine, error: "no graphics card" }), at(22, 9)), /no graphics card/);
  assert.match(detectionTrouble(overview(fine, "AV1 is not supported"), at(22, 9)), /on Gate: AV1/);
});

test("a click near an event finds the closest one", () => {
  const list = [event(1, 10_000), event(2, 17_000)];
  assert.equal(eventNear(list, 16_500, 1000)?.id, 2);
  assert.equal(eventNear(list, 9_500, 1000)?.id, 1);
  assert.equal(eventNear(list, 5000, 1000), undefined);
});

test("a doubtful event says so and can be left out", () => {
  const e = event(1, 0);
  assert.equal(nameOf(e), "Person");
  assert.equal(nameOf({ ...e, description: { text: "A man.", confirmed: true } }), "Person");
  assert.equal(nameOf({ ...e, description: { text: "A bush.", confirmed: false } }), "Person?");
  const choice = parseChoice("sure=1&object=dog");
  assert.equal(choice.sure, true);
  assert.equal(choiceAddress(choice), "?object=dog&sure=1");
  assert.equal(choiceQuery(choice), "object=dog&hide_doubtful=true");
});
