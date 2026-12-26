import assert from "node:assert/strict";
import { test } from "node:test";
import { addresses, allBookmarks, allows, type Bookmark, byDay, detailsOf, example, find, switchExample, titleOf } from "./bookmarks.ts";

const at = (y: number, m: number, d: number, h: number, min = 0) => new Date(y, m - 1, d, h, min).getTime();
const mark = (start_ms: number, more: Partial<Bookmark> = {}): Bookmark => ({
  id: start_ms,
  camera: "gate",
  start_ms,
  end_ms: start_ms,
  text: "Doorbell",
  source: "Front door",
  ...more,
});

test("a bookmark says what, where, when and by whom", () => {
  const start = at(2026, 12, 24, 14, 30);
  assert.equal(detailsOf(mark(start), "Gate"), "Gate · 14:30:00 · by Front door");
  assert.equal(detailsOf(mark(start, { end_ms: start + 12_000, source: null }), "Gate"), "Gate · 14:30:00 · 12 s");
  assert.equal(titleOf(mark(start, { text: "" })), "Bookmark");
});

test("bookmarks are listed by day", () => {
  const now = at(2026, 12, 25, 9);
  const list = [mark(at(2026, 12, 25, 8)), mark(at(2026, 12, 25, 0)), mark(at(2026, 12, 24, 23, 59)), mark(at(2026, 12, 20, 5)), mark(at(2025, 12, 20, 5))];
  assert.deepEqual(
    byDay(list, now).map(({ day, list }) => [day, list.length]),
    [["Today", 2], ["Yesterday", 1], ["December 20", 1], ["December 20, 2025", 1]],
  );
});

test("bookmarks are found by text, camera and program", () => {
  const list = [mark(1), mark(2, { text: "", source: "eva", camera: "yard" })];
  const ids = (words: string) => find(list, words, (c) => (c === "yard" ? "Back garden" : c)).map((b) => b.id);
  assert.deepEqual(ids(""), [1, 2]);
  assert.deepEqual(ids("door BELL"), [1]);
  assert.deepEqual(ids("garden"), [2]);
  assert.deepEqual(ids("bookmark eva"), [2]);
  assert.deepEqual(ids("garden door"), []);
});

test("the example is one command", () => {
  const text = example("http://nvr:8080", "nvr_1", "gate");
  assert.ok(text.split("\n").slice(0, -1).every((line) => line.endsWith("\\")));
  assert.deepEqual(JSON.parse(/-d '(.*)'$/.exec(text)?.[1] ?? ""), { camera: "gate", text: "Doorbell" });
});

test("a key that switches tells how", () => {
  const text = switchExample("http://nvr:8080", "nvr_1");
  assert.ok(text.startsWith("curl -X PUT http://nvr:8080/api/mode \\\n"));
  assert.ok(text.split("\n").slice(0, -1).every((line) => line.endsWith("\\")));
  assert.deepEqual(JSON.parse(/-d '(.*)'$/.exec(text)?.[1] ?? ""), { away: true });
  assert.equal(allows({ reads: false }), "Adds bookmarks");
  assert.equal(allows({ reads: true, switches: true }), "Reads and adds bookmarks, switches home and away");
});

test("a program finds the picture and the live video of a camera", () => {
  const found = new Map(addresses("http://nvr:8080", "gate"));
  assert.equal(found.get("Picture"), "http://nvr:8080/api/cameras/gate/picture.jpg");
  assert.equal(found.get("Live video"), "http://nvr:8080/api/cameras/gate/live.mp4");
});

test("a day with more bookmarks than come at once is complete", async () => {
  const list = Array.from({ length: 12 }, (_, i) => mark(100 - Math.floor(i / 2), { id: i }));
  const asked: number[] = [];
  const get = async (to: number) => {
    asked.push(to);
    const fits = list.filter((b) => b.start_ms < to);
    return { bookmarks: fits.slice(0, 5), more: fits.length > 5 };
  };
  assert.deepEqual((await allBookmarks(get, 200)).map((b) => b.id), list.map((b) => b.id));
  assert.ok(asked.length < 6);
});
