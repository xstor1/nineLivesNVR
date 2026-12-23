import assert from "node:assert/strict";
import { test } from "node:test";
import { Glimpses } from "./glimpses.ts";

test("a picture stands for its whole part of the recording", () => {
  const all = new Glimpses(() => {});
  all.add({ camera: "a", covers: [1000, 9000], url: "one" });
  assert.equal(all.find("a", 1000)?.url, "one");
  assert.equal(all.find("a", 8999)?.url, "one");
  assert.equal(all.find("a", 9000), undefined);
  assert.equal(all.find("b", 5000), undefined);
});

test("only the pictures used last are kept", () => {
  const forgotten: string[] = [];
  const all = new Glimpses((url) => forgotten.push(url));
  for (let i = 0; i < 40; i++) all.add({ camera: "a", covers: [i, i + 1], url: `${i}` });
  all.find("a", 0);
  all.add({ camera: "a", covers: [40, 41], url: "40" });
  assert.deepEqual(forgotten, ["1"]);
  assert.equal(all.find("a", 0)?.url, "0");
  all.add({ camera: "a", covers: [40, 45], url: "longer" });
  assert.deepEqual(forgotten, ["1", "40"]);
  assert.equal(all.find("a", 44)?.url, "longer");
});
