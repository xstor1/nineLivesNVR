import assert from "node:assert/strict";
import { test } from "node:test";
import { KEYS } from "./keys.ts";

test("each key is there once in its place", () => {
  // A list with the same key twice cannot be drawn, and the whole page stays empty.
  const once = (names: string[]) => assert.equal(new Set(names).size, names.length, names.join(", "));
  once(KEYS.map(([title]) => title));
  for (const [, keys] of KEYS) once(keys.map(([key]) => key));
});
