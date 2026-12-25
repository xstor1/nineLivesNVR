import assert from "node:assert/strict";
import { test } from "node:test";
import type { Export } from "./api.ts";
import { detailsOf, find, isWaiting, isYoung, nameOfFile, progress, reaches, titleOf } from "./exports.ts";

const NOW = new Date(2026, 11, 22, 14, 32).getTime();
const one = (change: Partial<Export> = {}): Export => ({
  id: "gate-1",
  camera: "gate",
  title: "Front gate",
  name: null,
  start_ms: new Date(2026, 6, 1, 9, 12).getTime(),
  end_ms: new Date(2026, 6, 1, 23, 52).getTime(),
  created_ms: NOW,
  bytes: 50_626_770_344,
  picture: true,
  done: 1,
  error: null,
  speed: null,
  missing_ms: 0,
  damaged_ms: 0,
  link_until_ms: null,
  ...change,
});

test("an export says what it is", () => {
  assert.equal(titleOf(one()), "Front gate");
  assert.equal(detailsOf(one(), NOW), "July 1, 09:12 · 14 h 40 min · 51 GB");
  const named = one({ name: "Lost: harvester" });
  assert.equal(titleOf(named), "Lost: harvester");
  assert.equal(detailsOf(named, NOW), "Front gate · July 1, 09:12 · 14 h 40 min · 51 GB");
  assert.equal(nameOfFile(named), "Lost harvester 2026-07-01 09.12.00.mp4");
  assert.match(detailsOf(one({ missing_ms: 120_000 }), NOW), / · 2 min of it could not be saved$/);
  assert.match(detailsOf(one({ damaged_ms: 1600 }), NOW), / · picture damaged for 2 s$/);
  const later = new Date(2027, 2, 1).getTime();
  assert.match(detailsOf(one(), later), /^July 1, 09:12 2026 · |^July 1, 2026, 09:12 · /);
});

test("one that is being made says how far it is", () => {
  assert.equal(progress(one({ done: 0 })), "Waiting to be saved");
  assert.equal(progress(one({ done: 0.429 })), "Being saved, 42 %");
  const failed = one({ done: 0.4, error: "there is not enough space" });
  assert.equal(progress(failed), "Failed: there is not enough space");
  assert.deepEqual([one(), one({ done: 0 }), failed].map(isWaiting), [false, true, false]);
});

test("exports are found by words from their name and camera", () => {
  const list = [one({ name: "Harvester in the field" }), one({ title: "Yard", camera: "yard" })];
  assert.equal(find(list, "").length, 2);
  assert.deepEqual(find(list, " FIELD gate").map((e) => e.name), ["Harvester in the field"]);
  assert.equal(find(list, "yard")[0]?.title, "Yard");
  assert.equal(find(list, "cellar").length, 0);
});

test("only a recording that still exists can be opened", () => {
  assert.equal(isYoung(one(), null), false);
  assert.equal(isYoung(one(), NOW), false);
  assert.equal(isYoung(one(), one().start_ms - 1), true);
});

test("a link says who can use it", () => {
  for (const host of ["localhost", "127.0.0.1", "[::1]"]) assert.match(reaches(host), /only on this computer/, host);
  for (const host of ["192.168.0.10", "10.1.2.3", "172.16.0.1", "172.31.9.9", "kamery", "nvr.local", "[fd00::1]"])
    assert.match(reaches(host), /only in your network/, host);
  for (const host of ["cameras.example.com", "172.32.0.1", "192.169.0.1", "81.2.3.4"]) assert.match(reaches(host), /everybody/, host);
});
