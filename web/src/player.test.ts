import assert from "node:assert/strict";
import { test } from "node:test";
import { failure } from "./player.ts";

test("a recording that cannot be loaded says why", () => {
  assert.deepEqual(failure(404), { text: "Nothing was recorded at this time.", missing: true });
  for (const status of [200, 503, undefined]) {
    assert.deepEqual(failure(status), { text: "The recording cannot be played.", missing: false });
  }
});
