import assert from "node:assert/strict";
import { test } from "node:test";
import { Glimpses, inTurn, MOST } from "./glimpses.ts";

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
  for (let i = 0; i < MOST; i++) all.add({ camera: "a", covers: [i, i + 1], url: `${i}` });
  all.find("a", 0);
  all.add({ camera: "a", covers: [MOST, MOST + 1], url: "new" });
  assert.deepEqual(forgotten, ["1"]);
  assert.equal(all.find("a", 0)?.url, "0");
  all.add({ camera: "a", covers: [MOST, MOST + 5], url: "longer" });
  assert.deepEqual(forgotten, ["1", "2"]);
  assert.equal(all.find("a", MOST + 4)?.url, "longer");
});

test("two that ask for the same at once get the same picture", () => {
  const forgotten: string[] = [];
  const all = new Glimpses((url) => forgotten.push(url));
  assert.equal(all.add({ camera: "a", covers: [0, 9], url: "first" }).url, "first");
  assert.equal(all.add({ camera: "a", covers: [0, 9], url: "second" }).url, "first");
  assert.deepEqual(forgotten, ["second"]);
  // A page may still show the shorter one.
  assert.equal(all.add({ camera: "a", covers: [0, 12], url: "longer" }).url, "longer");
  assert.deepEqual(forgotten, ["second"]);
});

test("only two pictures are loaded at once, in the order they were asked for", async () => {
  const started: number[] = [];
  const ends: (() => void)[] = [];
  const work = (i: number) =>
    inTurn(async () => {
      started.push(i);
      await new Promise<void>((end) => (ends[i] = end));
      // One that fails makes room as well.
      if (i === 1) throw new Error("no");
    });
  const all = [0, 1, 2, 3].map(work);
  assert.deepEqual(started, [0, 1]);
  ends[1]?.();
  await assert.rejects(all[1] ?? Promise.resolve());
  assert.deepEqual(started, [0, 1, 2]);
  for (const i of [0, 2, 3]) {
    ends[i]?.();
    await all[i];
  }
  assert.deepEqual(started, [0, 1, 2, 3]);
});
