import assert from "node:assert/strict";
import { test } from "node:test";
import type { Camera, Overview } from "./api.ts";
import { history, inGroups, isOffline, offlineSince, present, summary, trouble, unusual, unusualTitle } from "./status.ts";

const NOW = new Date(2026, 11, 22, 14, 32).getTime();

const camera = (title: string, change: Partial<Camera> = {}): Camera => ({
  name: title.toLowerCase(),
  title,
  groups: [],
  turns: false,
  sound: false,
  state: "recording",
  error: null,
  damaged: false,
  last_frame_ms: NOW,
  oldest_ms: null,
  newest_ms: null,
  width: 1920,
  height: 1080,
  detect: null,
  own_events: null,
  ...change,
});
const dead = (title: string) => camera(title, { state: "waiting", error: "no answer" });
const overview = (cameras: Camera[], running = true): Overview => ({
  now_ms: NOW,
  version: "d66f450", update: null,
  recorder: { running, seen_ms: NOW, free_bytes: 0, error: null },
  analyzer: null,
  exports: false,
  new: null,
  mode: null,
  load: { cpu: null, gpu: null, disk: null },
  cameras,
});

test("the headline says what is wrong, and where", () => {
  const [a, b, c] = [camera("Gate"), camera("Yard"), camera("Hall")];
  const say = (...list: Camera[]) => {
    const s = summary(overview(list));
    return `${s.title}|${s.detail}|${s.bad}`;
  };
  assert.equal(say(a), "Gate is recording||false");
  assert.equal(say(a, b), "Both cameras are recording||false");
  assert.equal(say(a, b, c), "All 3 cameras are recording||false");
  assert.equal(say(a, b, dead("Shop")), "Shop is offline|The other 2 cameras are recording.|true");
  assert.equal(say(a, dead("Shop")), "Shop is offline|The other camera is recording.|true");
  assert.equal(say(dead("Shop"), dead("Dock")), "Shop and Dock are offline|Nothing is being recorded.|true");
  assert.equal(say(a, dead("X"), dead("Y"), dead("Z")), "3 cameras are offline|The other camera is recording.|true");
  assert.equal(say(a, camera("New", { state: "connecting" })), "Connecting to 1 camera|The other camera is recording.|false");
  const bad = camera("Dock", { damaged: true });
  const why = "It is recorded, but data gets lost on the way. Check the cable or Wi-Fi.";
  assert.equal(say(a, bad), `Dock has a damaged picture|${why}|true`);
  assert.equal(say(bad, bad), `2 cameras have a damaged picture|${why}|true`);
  assert.equal(trouble(bad, NOW), "Damaged picture");
  assert.equal(trouble({ ...bad, state: "connecting" }, NOW), "Damaged picture");
  // A camera that is gone is the bigger problem.
  assert.equal(say(bad, dead("Shop")), "Shop is offline|The other camera is recording.|true");
  const full = camera("Shop", { error: "cannot write the recording" });
  assert.equal(say(a, full), "Shop is not recording|The other camera is recording.|true");
  assert.equal(say(a, full, dead("X")), "Shop and X are not recording|The other camera is recording.|true");
  assert.equal(say(), "No cameras yet|Add the first one, or take them over from Frigate.|false");
  assert.equal(summary(overview([a], false)).title, "Not recording");
  assert.equal(summary(overview([a, dead("Shop")])).camera?.title, "Shop");
});

test("pictures that are not saved are a trouble too", () => {
  assert.equal(trouble(camera("Gate"), NOW), "");
  assert.equal(trouble(camera("Gate", { error: "cannot write" }), NOW), "Not being saved");
});

test("a camera that is being tried again stays offline", () => {
  assert.equal(isOffline(camera("Gate", { state: "connecting", error: "no answer" })), true);
  assert.equal(isOffline(camera("Gate", { state: "connecting" })), false);
  assert.equal(isOffline(camera("Gate", { error: "cannot write" })), false);
});

test("an outage says since when, also after a restart of the recorder", () => {
  const seen = new Date(2026, 11, 20, 8, 5).getTime();
  assert.equal(offlineSince(camera("A", { last_frame_ms: seen }), NOW), "Offline since December 20, 08:05");
  assert.equal(offlineSince(camera("A", { last_frame_ms: null, newest_ms: seen }), NOW), "Offline since December 20, 08:05");
  assert.equal(offlineSince(camera("A", { last_frame_ms: null }), NOW), "No picture yet");
});

test("history reaches to the oldest recording of any camera", () => {
  const [a, b] = [new Date(2026, 10, 28).getTime(), new Date(2026, 11, 1).getTime()];
  assert.equal(history([camera("A", { oldest_ms: b }), camera("B", { oldest_ms: a }), camera("C")], NOW), "Recordings go back to November 28.");
  assert.equal(history([camera("A")], NOW), "");
});

test("what is in front of a camera is one short text", () => {
  const detect = { state: "running" as const, error: null, zones: [], objects: [], motion_ms: 0, present: ["person" as const, "car" as const], unusual_ms: null };
  assert.equal(present(camera("Gate", { detect })), "Person, car");
  assert.equal(present(camera("Gate")), "");
});

test("groups choose cameras, one that does not exist hides nothing", () => {
  const list = [camera("Gate", { groups: ["Outside", "Street"] }), camera("Hall", { groups: ["Inside"] }), camera("Shed")];
  const names = (groups: string[]) => inGroups(list, groups).map((c) => c.title);
  assert.deepEqual(names(["Outside"]), ["Gate"]);
  assert.deepEqual(names(["Inside", "Street"]), ["Gate", "Hall"]);
  assert.deepEqual(names([]), ["Gate", "Hall", "Shed"]);
  assert.deepEqual(names(["Garden"]), ["Gate", "Hall", "Shed"]);
});

test("a camera that seems to be covered is named, unless it has a worse trouble", () => {
  const detect = { state: "running" as const, error: null, zones: [], objects: [], motion_ms: 0, present: [], unusual_ms: NOW };
  const [gate, yard] = [camera("Gate", { detect }), camera("Yard", { detect })];
  const fine = camera("Hall", { detect: { ...detect, unusual_ms: null } });
  const offline = camera("Attic", { detect, state: "waiting", error: "no answer" });
  assert.equal(unusualTitle([fine, offline, camera("Shed")]), "");
  assert.equal(unusualTitle([fine, gate]), "Gate may be covered or turned");
  assert.equal(unusualTitle([gate, yard, offline]), "2 cameras may be covered or turned");
  assert.deepEqual(unusual([fine, yard]), [yard]);
});
