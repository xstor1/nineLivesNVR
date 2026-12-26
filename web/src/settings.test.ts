import assert from "node:assert/strict";
import { test } from "node:test";
import { backedUp, copied, formOfGeneral, type General, meaning, patchOfGeneral, wrongIn } from "./settings.ts";

const general = (values: General["values"]): General => ({
  values,
  defaults: {
    storage: { keep_days: "auto", keep_motion_days: "auto", keep_events_days: "auto", before_event_s: 5, after_event_s: 5, min_free_gb: 20, max_gb: null, backup: true },
    detect: { enabled: true, objects: ["person", "car"], min_score: null, fps: 5, motion_threshold: 20, min_size: 0, keep_days: 60 },
    mqtt: { topic: "ninelives" },
    copies: { keep_days: 30, max_mbit: 100 },
  },
  messages: [],
  copies: null,
  backup: null,
  notices: { sent: {}, mqtt: null, alive: { time_ms: null, error: null } },
  users: [],
  detects: true,
  fixed: { recordings: "/r", data: "/d", exports: null, listen: "", https: false },
});

test("the copy beside the recordings is on unless somebody switches it off", () => {
  const g = general({});
  assert.deepEqual(patchOfGeneral({ ...formOfGeneral(g), backup: false }, g), { storage: { backup: false } });
  const off = general({ storage: { backup: false } });
  assert.deepEqual(patchOfGeneral({ ...formOfGeneral(off), backup: true }, off), { storage: { backup: true } });
  const now = new Date(2026, 11, 25, 12).getTime();
  const at = (b: object) => backedUp({ time_ms: now - 3_600_000, error: null, same_disk: false, ...b }, now);
  assert.equal(at({}), "Last copied at 11:00.");
  assert.match(at({ same_disk: true }), /same disk/);
  assert.match(at({ error: "events.db: there is too little space" }), /does not work: events.db.*Last copied/);
  assert.match(at({ time_ms: null }), /being made/);
});

test("an untouched form changes nothing", () => {
  for (const values of [{}, { storage: { keep_days: 7 as const, max_gb: 5 }, detect: { min_scores: { cat: 0.7 } }, describe: { server: "http://h" } }]) {
    const g = general(values);
    assert.deepEqual(patchOfGeneral(formOfGeneral(g), g), {});
    assert.equal(wrongIn(formOfGeneral(g)), undefined);
  }
});

test("only what differs is sent, and a default is removed", () => {
  const g = general({ storage: { keep_days: 7, min_free_gb: 500 }, detect: { min_scores: { cat: 0.7, dog: 0.5 } } });
  const form = { ...formOfGeneral(g), keep: "", events: "30", free: "20", sures: { cat: "80" }, search: false };
  assert.deepEqual(patchOfGeneral(form, g), {
    storage: { keep_days: null, keep_events_days: 30, min_free_gb: null },
    detect: { min_scores: { cat: 0.8, dog: null } },
    search: { enabled: false },
  });
});

test("mistakes are told in words", () => {
  const form = formOfGeneral(general({}));
  assert.match(wrongIn({ ...form, keep: "week" }) ?? "", /days for recordings/);
  assert.match(wrongIn({ ...form, free: "" }) ?? "", /free space/);
  assert.match(wrongIn({ ...form, objects: [] }) ?? "", /at least one/);
  assert.match(wrongIn({ ...form, describe: true }) ?? "", /address/);
  assert.equal(wrongIn({ ...form, keep: "0,5" }), undefined);
});

test("days are explained", () => {
  const text = (keep: string, motion: string, events: string) => meaning({ keep, motion, events });
  assert.match(text("", "", ""), /oldest recordings are overwritten\.$/);
  assert.match(text("", "", "30"), /with events are overwritten last, for 30 days/);
  assert.match(text("7", "1", "30"), /for 7 days, less if .* with events stay for 30 days\.$/);
  assert.match(text("0", "", "1"), /ten minutes\. Those with events stay for 1 day\./);
});

test("the address for the sign of life stays unless there is a new one", () => {
  const none = general({});
  const empty = { ...formOfGeneral(none), alive: true };
  assert.match(wrongIn(empty, none) ?? "", /sign of life/);
  assert.deepEqual(patchOfGeneral({ ...empty, aliveUrl: " https://hc-ping.com/x " }, none), { alive: { enabled: true, url: "https://hc-ping.com/x" } });
  const g = general({ alive: { host: "hc-ping.com" } });
  const form = formOfGeneral(g);
  assert.equal(form.alive, true);
  assert.equal(wrongIn(form, g), undefined);
  assert.deepEqual(patchOfGeneral({ ...form, alive: false }, g), { alive: { enabled: false } });
});

test("the password of MQTT stays unless there is a new one or nobody to log in", () => {
  const g = general({ mqtt: { server: "ha.local", username: "me", password: true } });
  const form = formOfGeneral(g);
  assert.deepEqual(patchOfGeneral({ ...form, topic: "house" }, g), { mqtt: { topic: "house" } });
  assert.deepEqual(patchOfGeneral({ ...form, mqttUser: "" }, g), { mqtt: { username: null, password: null } });
  assert.match(wrongIn({ ...form, broker: "" }) ?? "", /broker/);
  const safe = { ...form, mqttEncrypted: true, mqttCertificate: " -----BEGIN CERTIFICATE-----\n" };
  assert.deepEqual(patchOfGeneral(safe, g), { mqtt: { encrypted: true, certificate: "-----BEGIN CERTIFICATE-----" } });
  assert.deepEqual(patchOfGeneral({ ...form, mqttCertificate: "wrong" }, g), {});
  const was = general({ mqtt: { server: "ha.local", encrypted: true, certificate: "x" } });
  assert.deepEqual(patchOfGeneral({ ...formOfGeneral(was), mqttEncrypted: false }, was), {
    mqtt: { encrypted: null, certificate: null },
  });
});

test("a place for copies is entered, moved and turned off", () => {
  const none = general({});
  const empty = { ...formOfGeneral(none), copies: true };
  assert.match(wrongIn(empty, none) ?? "", /address for the copies/);
  assert.match(wrongIn({ ...empty, copiesUrl: "https://nas/", copiesKeep: "x" }) ?? "", /days for copies/);
  const filled = { ...empty, copiesUrl: " https://nas/dav ", copiesUser: "me", copiesPassword: "secret", copiesKeep: "14" };
  assert.deepEqual(patchOfGeneral(filled, none), { copies: { enabled: true, url: "https://nas/dav", username: "me", password: "secret", keep_days: 14 } });
  const g = general({ copies: { url: "https://nas/dav", username: "me", password: true, max_mbit: 5 } });
  const form = formOfGeneral(g);
  assert.deepEqual(patchOfGeneral(form, g), {});
  assert.deepEqual(patchOfGeneral({ ...form, copiesUser: "", copiesSpeed: "100" }, g), { copies: { username: null, password: null, max_mbit: null } });
});

test("it is told how the copies go", () => {
  const now = new Date(2026, 11, 25, 12).getTime();
  const copies = { time_ms: null, error: null, works: true, bytes: 0, oldest_ms: null };
  assert.match(copied(copies, now), /first copy follows/);
  assert.match(copied({ ...copies, works: false }, now), /^Trying/);
  const some = { ...copies, bytes: 3.4e9, oldest_ms: now - 3 * 86_400_000, time_ms: now - 60_000 };
  assert.match(copied(some, now), /^It works\. The last copied recording ended at 11:59\. 3\.4 GB are there, the oldest recorded on /);
  assert.match(copied({ ...some, error: "the server cannot be reached" }, now), /^Not copied at the moment: the server cannot be reached\. What is missing will follow/);
});
