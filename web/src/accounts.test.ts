import assert from "node:assert/strict";
import { test } from "node:test";
import { sightOf, toggled } from "./accounts.ts";
import type { Overview } from "./api.ts";
import { menuOf, pagesOf } from "./pages.ts";

test("cameras are chosen one by one", () => {
  assert.deepEqual(toggled(["a"], "b"), ["a", "b"]);
  assert.deepEqual(toggled(["a", "b"], "a"), ["b"]);
});

test("it is said what somebody sees", () => {
  const cameras = ["gate", "yard", "hall"].map((name) => ({ name, title: name.toUpperCase() }));
  assert.equal(sightOf(null, cameras), "All cameras");
  assert.equal(sightOf([], cameras), "No camera");
  assert.equal(sightOf(["gone"], cameras), "No camera");
  assert.equal(sightOf(["gate", "gone"], cameras), "GATE");
  assert.equal(sightOf(["gate", "hall"], cameras), "2 of 3 cameras");
});

test("who sees some cameras is not sent to pages that are refused", () => {
  const overview = { analyzer: { seen_ms: 1 }, exports: true } as Overview;
  const names = (limited: boolean) => menuOf(overview, true, limited).setup.map(([name]) => name);
  assert.deepEqual(names(false), ["storage", "system", "settings"]);
  assert.deepEqual(names(true), ["settings"]);
  assert.ok(!pagesOf(overview, true, true).some((p) => p.href === "#system"));
});
