import assert from "node:assert/strict";
import { test } from "node:test";
import { chosenText, groupLink, toggled } from "./groups.ts";

test("the address keeps every chosen group", () => {
  const link = groupLink("wall", ["Up & down", "Yard"]);
  assert.deepEqual(new URLSearchParams(link.split("?")[1]).getAll("group"), ["Up & down", "Yard"]);
  assert.equal(groupLink("home", []), "#home");
});

test("a group is chosen and left out again", () => {
  assert.deepEqual(toggled(["a"], "b"), ["a", "b"]);
  assert.deepEqual(toggled(["a", "b"], "a"), ["b"]);
});

test("the list says what is chosen", () => {
  assert.equal(chosenText([]), "All groups");
  assert.equal(chosenText(["a", "b"]), "a, b");
  assert.equal(chosenText(["a", "b", "c"]), "3 groups");
});
