import assert from "node:assert/strict";
import { test } from "node:test";

import { bytesOf, keepSpot, spotFrom, spotName, spotPicture } from "./spot.ts";

test("a drawn picture is remembered by its place and time", () => {
  const name = spotName("back-yard", 1700.9);
  assert.equal(name, "back-yard@1700");
  assert.deepEqual(spotFrom(name), { camera: "back-yard", ms: 1700 });
  for (const wrong of ["", "a", "a@", "@1", "a b@1", "a@x"]) assert.equal(spotFrom(wrong), undefined, wrong);
  // There is no storage here, as in a browser that forbids it.
  assert.equal(spotPicture(name), undefined);
  keepSpot(name, "data:image/jpeg;base64,/9j/");
  assert.equal(spotPicture(name), "data:image/jpeg;base64,/9j/");
  assert.deepEqual([...bytesOf(spotPicture(name) ?? "")], [0xff, 0xd8, 0xff]);
});
