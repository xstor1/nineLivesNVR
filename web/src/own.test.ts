import assert from "node:assert/strict";
import { test } from "node:test";
import { heard, offered } from "./own.ts";

const NOW = new Date(2026, 11, 25, 14, 0).getTime();
const RUNG = new Date(2026, 11, 25, 13, 20).getTime();

test("it is told how the listening goes", () => {
  assert.equal(heard({ on: false, error: null, last: null }, NOW), "Connecting…");
  assert.equal(heard({ on: true, error: null, last: null }, NOW), "The camera is connected. It has not told anything yet.");
  assert.equal(heard({ on: true, error: null, last: ["doorbell", RUNG] }, NOW), "The camera is connected. Last: Doorbell at 13:20.");
  assert.equal(
    heard({ on: false, error: "the camera does not answer", last: ["input", RUNG] }, NOW),
    "It does not tell anything now: the camera does not answer. Last: Alarm input at 13:20.",
  );
});

test("what a camera offers is named", () => {
  assert.equal(offered(["doorbell", "line"]), "It says that it can tell: Doorbell, Line crossed.");
  assert.match(offered([]), /does not say/);
});
