import assert from "node:assert/strict";
import { test } from "node:test";
import { numberKeys } from "./numbers.ts";

test("numbers with two digits can be typed", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const picked: number[] = [];
  const press = numberKeys(() => 12, (i) => picked.push(i));
  assert.equal(press("x"), false);
  press("7");
  assert.deepEqual(picked, [6]);
  press("1");
  assert.deepEqual(picked, [6], "it may still become 12");
  press("2");
  assert.deepEqual(picked, [6, 11]);
  press("1");
  t.mock.timers.tick(700);
  assert.deepEqual(picked, [6, 11, 0]);
  press("0");
  t.mock.timers.tick(700);
  assert.deepEqual(picked, [6, 11, 0]);
});
