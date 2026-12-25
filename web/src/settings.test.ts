import assert from "node:assert/strict";
import { test } from "node:test";
import { formOfGeneral, type General, meaning, patchOfGeneral, wrongIn } from "./settings.ts";

const general = (values: General["values"]): General => ({
  values,
  defaults: {
    storage: { keep_days: "auto", keep_motion_days: "auto", keep_events_days: "auto", before_event_s: 5, after_event_s: 5, min_free_gb: 20, max_gb: null },
    detect: { enabled: true, objects: ["person", "car"], min_score: null, fps: 5, motion_threshold: 20, min_size: 0, keep_days: 60 },
    mqtt: { topic: "ninelives" },
  },
  messages: [],
  notices: { sent: {}, mqtt: null, alive: { time_ms: null, error: null } },
  users: [],
  detects: true,
  fixed: { recordings: "/r", data: "/d", exports: null, listen: "", https: false },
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
});
