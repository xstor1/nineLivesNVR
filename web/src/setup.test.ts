import assert from "node:assert/strict";
import { test } from "node:test";
import { aboutNearby, advice, choose, type CameraSetup, formOf, groupsOf, hostOfNearby, inOrder, moved, type Nearby, patchOf, type Seen, shortName, turning, usualPort } from "./setup.ts";

const defaults = { keep_days: 7, keep_motion_days: null, keep_events_days: null, detect: true, objects: ["person", "cat"] as const, min_score: null, fps: 5, motion_threshold: 20, min_size: 0, recognise: true };
const usual = { ...defaults, objects: [...defaults.objects] };
const gate: CameraSetup = {
  name: "gate",
  title: "Front gate",
  groups: ["Outside"],
  enabled: true,
  main: "rtsp://10.0.0.1/main",
  sub: null,
  username: "me",
  has_password: true,
  transport: "tcp",
  keep_days: null,
  keep_motion_days: null,
  keep_events_days: null,
  detect: { min_score: 0.7 },
  ptz_port: null,
  own_events: null,
  own_events_port: null,
  onvif_username: null,
  has_onvif_password: false,
  sound: false,
};

test("sound is off until somebody wants it", () => {
  const before = formOf(undefined, usual);
  assert.equal(before.sound, false);
  assert.deepEqual(patchOf({ ...before, name: "a", main: "rtsp://h/", sound: true }, before, true), { name: "a", main: "rtsp://h/", sound: true });
  const picture = { codec: "avc1.640033", width: 1920, height: 1080, fps: 25, picture: "" };
  const told = (sound: boolean, wanted: boolean) => advice({ main: { ...picture, sound }, sub: { ...picture, sound: false } }, wanted).length;
  assert.deepEqual([told(true, true), told(false, false), told(false, true)], [0, 0, 1]);
});

test("names for files come from the title", () => {
  assert.equal(shortName("Přední brána 2", []), "predni-brana-2");
  assert.equal(shortName("Gate", ["GATE", "gate-2"]), "gate-3");
  assert.equal(shortName("猫", []), "camera");
});

test("only what changed is sent", () => {
  const before = formOf(gate, usual);
  assert.deepEqual(patchOf({ ...before }, before, false), {});
  const after = { ...before, title: " Gate ", sub: "rtsp://10.0.0.1/sub", keep: "1,5", events: "auto", fps: "2", size: "7,5", detect: false, sure: "" };
  assert.deepEqual(patchOf(after, before, false), {
    title: "Gate",
    sub: "rtsp://10.0.0.1/sub",
    keep_days: 1.5,
    keep_events_days: "auto",
    detect: { enabled: false, min_score: null, fps: 2, min_size: 0.075 },
  });
  const cleared = patchOf({ ...before, username: "", groups: [], objects: ["cat", "person"] }, before, false);
  assert.deepEqual(cleared, { username: null, group: null });
  assert.deepEqual(patchOf({ ...before, password: "x" }, before, false), { password: "x" });
});

test("a new camera has a name", () => {
  const empty = formOf(undefined, usual);
  const patch = patchOf({ ...empty, title: "Yard", name: "yard", main: "rtsp://h/" }, empty, true);
  assert.deepEqual(patch, { name: "yard", title: "Yard", main: "rtsp://h/" });
});

test("groups list their cameras", () => {
  const cameras = [gate, { ...gate, name: "yard", groups: ["Street", "Outside"] }];
  assert.deepEqual(groupsOf(cameras), [
    { name: "Outside", cameras: ["gate", "yard"] },
    { name: "Street", cameras: ["yard"] },
  ]);
});

test("things move to another place", () => {
  assert.deepEqual(moved(["a", "b", "c"], 0, 2), ["b", "c", "a"]);
  assert.deepEqual(moved(["a", "b", "c"], 2, -5), ["c", "a", "b"]);
  assert.deepEqual(moved(["a"], 4, 0), ["a"]);
});

test("the best two streams are chosen", () => {
  const s = (width: number, height: number, url: string, codec = "H264") => ({ name: url, codec, width, height, url });
  const list = [s(640, 360, "small"), s(1280, 720, "middle"), s(3840, 2160, "big"), s(320, 180, "tiny"), s(9999, 9999, "jpg", "JPEG")];
  assert.deepEqual(choose(list), { main: "big", sub: "small" });
  assert.deepEqual(choose([s(640, 360, "one"), s(640, 360, "one")]), { main: "one", sub: "" });
  assert.deepEqual(choose([]), { main: "", sub: "" });
});

test("streams are commented", () => {
  const seen = (width: number, height: number, codec = "avc1.640033"): Seen => ({ codec, width, height, fps: 12, picture: "", sound: false });
  assert.deepEqual(advice({ main: seen(3840, 2160), sub: seen(640, 480) }, false), []);
  assert.match(advice({ main: seen(640, 480), sub: seen(1280, 720) }, false).join(), /swapped/);
  assert.match(advice({ main: seen(3840, 2160, "hvc1.1"), sub: null }, false).join(), /H\.265.*Without a second/s);
  assert.deepEqual(advice({ main: { error: "x" }, sub: seen(640, 480) }, false), []);
});

test("whether a covered camera is told is only sent when it changed", () => {
  const before = formOf(gate, usual);
  assert.equal(before.watched, true);
  assert.deepEqual(patchOf({ ...before, watched: false }, before, false), { detect: { watch_view: false } });
  const off = formOf({ ...gate, detect: { watch_view: false } }, usual);
  assert.deepEqual(patchOf({ ...off, watched: true }, off, false), { detect: { watch_view: null } });
});

test("what a camera notices itself is asked for", () => {
  const before = formOf(gate, usual);
  const now = { ...before, own: ["person", "doorbell"] as typeof before.own, ownPort: "8000" };
  assert.deepEqual(patchOf(now, before, false), { own_events: ["doorbell", "person"], own_events_port: 8000 });
  const set = formOf({ ...gate, own_events: ["person", "doorbell"], own_events_port: 8000 }, usual);
  assert.deepEqual(patchOf({ ...set, own: ["doorbell", "person"] }, set, false), {});
  assert.deepEqual(patchOf({ ...set, own: [], ownPort: "" }, set, false), { own_events: null, own_events_port: null });
  const login = patchOf({ ...before, onvifUser: " nvr ", onvifPassword: "x" }, before, false);
  assert.deepEqual(login, { onvif_username: "nvr", onvif_password: "x" });
  assert.deepEqual(patchOf({ ...before, onvifPassword: "x" }, before, false), {});
  assert.deepEqual([usualPort(before), usualPort({ turns: "2020" })], ["80", "2020"]);
});

test("cameras in the network are listed with what helps to tell them apart", () => {
  const camera = (host: string, more: Partial<Nearby> = {}): Nearby => ({ host, port: 80, name: null, model: null, title: null, ...more });
  const about = (name: string | null, model: string | null) => aboutNearby(camera("10.0.0.2", { name, model })).title;
  assert.equal(about("HIKVISION", "DS-2CD2143"), "HIKVISION DS-2CD2143");
  assert.equal(about("HIKVISION DS-2CD2143", "DS-2CD2143"), "HIKVISION DS-2CD2143");
  assert.equal(about(null, "C320WS"), "C320WS");
  assert.deepEqual(aboutNearby(camera("10.0.0.2")), { title: "10.0.0.2", more: "" });
  assert.equal(hostOfNearby(camera("10.0.0.2", { port: 2020 })), "10.0.0.2:2020");
  const found = [camera("10.0.0.3", { title: "Gate" }), camera("10.0.0.20"), camera("10.0.0.9")];
  assert.deepEqual(inOrder(found).map((n) => n.host), ["10.0.0.9", "10.0.0.20", "10.0.0.3"]);
});

test("a camera that is not turned any more is still heard at its port", () => {
  const own = ["doorbell"] as const;
  assert.deepEqual(turning({ turns: "8000", own: [...own], ownPort: "" }, false), { turns: "", ownPort: "8000" });
  assert.deepEqual(turning({ turns: "8000", own: [...own], ownPort: "2020" }, false), { turns: "", ownPort: "2020" });
  assert.deepEqual(turning({ turns: "8000", own: [], ownPort: "" }, false), { turns: "", ownPort: "" });
  assert.deepEqual(turning({ turns: "", own: [...own], ownPort: "8000" }, true), { turns: "8000", ownPort: "8000" });
  assert.deepEqual(turning({ turns: "", own: [], ownPort: "" }, true), { turns: "80", ownPort: "" });
});
