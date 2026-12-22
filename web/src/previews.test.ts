import assert from "node:assert/strict";
import { test } from "node:test";
import { isTooMuch, moves } from "./previews.ts";

const tile = { count: 32, motion_ms: undefined, now_ms: 100_000, pointed: false };

test("few pictures always move, of many only the ones where something happens", () => {
  assert.equal(moves("auto", false, { ...tile, count: 9 }), true);
  assert.equal(moves("auto", false, tile), false);
  assert.equal(moves("auto", false, { ...tile, motion_ms: 95_000 }), true);
  assert.equal(moves("auto", false, { ...tile, motion_ms: 80_000 }), false);
  assert.equal(moves("auto", false, { ...tile, pointed: true }), true);
});

test("a weak computer gets less, whatever the number", () => {
  assert.equal(moves("auto", true, { ...tile, count: 4 }), false);
  assert.equal(moves("auto", true, { ...tile, count: 4, motion_ms: 99_000 }), true);
  assert.equal(isTooMuch(100, 10), false);
  assert.equal(isTooMuch(70, 30), true);
  assert.equal(isTooMuch(3, 3), false, "too few to tell");
});

test("the choice of a person comes first", () => {
  assert.equal(moves("all", true, tile), true);
  assert.equal(moves("still", false, { ...tile, count: 1, motion_ms: 100_000 }), false);
  assert.equal(moves("still", false, { ...tile, pointed: true }), true);
});
