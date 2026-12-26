import assert from "node:assert/strict";
import { test } from "node:test";
import type { Found } from "./api.ts";
import { AT_ONCE, collect, divider, MOST, table } from "./table.ts";

const T = new Date(2026, 11, 25, 21, 3, 12).getTime();
const found = (e: Partial<Found> = {}): Found => ({
  id: 1,
  camera: "gate",
  object: "person",
  start_ms: T,
  last_ms: T + 12_400,
  end_ms: T + 15_000,
  score: 0.9,
  best_ms: T,
  zones: [],
  description: null,
  recognised: { face: false, person: null, name: null, plate: null, plate_name: null },
  ...e,
});
const rows = (events: Found[], by = ",") => table(events, new Map([["gate", "Přední vrata"]]), "http://nvr/", by).split("\r\n");

test("events become rows, the oldest first", () => {
  const list = rows([
    found({ id: 2, camera: "gone", start_ms: T + 60_000, last_ms: T + 60_000, end_ms: null, object: "car", speed: { kmh: 51.6, zone: "Road" } }),
    found({ zones: ["Drive", "Door", "Drive"], description: { text: 'A "red" coat', confirmed: false } }),
  ]);
  assert.equal(list[0], '\uFEFF"Start","End","Seconds","Camera","What","Name","Number plate","Zones","km/h","Description","Link"');
  assert.match(
    list[1]!,
    /^"2026-12-25 21:03:12","2026-12-25 21:03:24",12,"Přední vrata","Person\?","","","Drive, Door","","A ""red"" coat","http:\/\/nvr\/#camera\/gate\//,
  );
  assert.match(list[2]!, /^"2026-12-25 21:04:12","",0,"gone","Car","","","",52,/);
  assert.equal(list.length, 4);
});

test("nothing that a camera has read is calculated", () => {
  for (const text of ["=1+1", "+1", "-1", "@SUM(A1)", " =1", "\t=1"]) {
    const [, row] = rows([found({ description: { text, confirmed: true } })]);
    assert.ok(row!.includes(`"'${text}"`), text);
  }
});

test("columns are divided as spreadsheets of that language expect it", () => {
  assert.equal(divider("en"), ",");
  assert.equal(divider("cs"), ";");
  assert.match(rows([found()], ";")[1]!, /^"[^"]+";"[^"]+";12;/);
});

test("all pages are collected, but not without an end", async () => {
  const asked: (string | undefined)[] = [];
  const two = await collect((before) => {
    asked.push(before);
    return Promise.resolve(before ? { events: [found({ id: 2 }), found({ id: 3 })], next: null } : { events: [found(), found({ id: 2 })], next: "a" });
  });
  assert.deepEqual([asked, two.events.map((e) => e.id), two.more], [[undefined, "a"], [1, 2, 3], false]);
  let id = 0;
  const page = () => Promise.resolve({ events: Array.from({ length: AT_ONCE }, () => found({ id: id++ })), next: "x" });
  const many = await collect(page);
  assert.deepEqual([many.events.length, many.more], [MOST, true]);
});
