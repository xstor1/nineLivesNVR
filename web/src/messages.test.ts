import assert from "node:assert/strict";
import { test } from "node:test";
import { formOfAlarm, formOfRule, isAboutNothing, patchOfRule, type Rule, secretTopic, summary, trialOfRule, wordsToChoose, wrongInRule } from "./messages.ts";

const place = { web: "http://nvr:8080", timezone: "Europe/Prague" };

test("secrets are sent only when somebody entered them", () => {
  const rule: Rule = { name: "phone", host: "ntfy.sh", token: true, objects: ["person"], pause_s: 300, from: "22:00", to: "06:00" };
  const form = formOfRule(rule);
  const patch = patchOfRule(form, place);
  assert.ok(!("url" in patch) && !("token" in patch));
  assert.equal(patch.pause_s, 300);
  assert.equal(patch.when, null);
  assert.equal(patchOfRule(formOfRule({ ...rule, when: "away" }), place).when, "away");
  assert.deepEqual([patch.from, patch.to, patch.timezone], ["22:00", "06:00", "Europe/Prague"]);
  const always = patchOfRule({ ...form, hours: false, url: " https://ntfy.sh/x " }, place);
  assert.deepEqual([always.from, always.to, always.url], [null, null, "https://ntfy.sh/x"]);
});

test("mistakes are told in words", () => {
  const form = { ...formOfRule(), name: "phone", url: "https://ntfy.sh/x" };
  assert.equal(wrongInRule(form, true), undefined);
  assert.match(wrongInRule({ ...form, url: "" }, true) ?? "", /address/);
  assert.equal(wrongInRule({ ...form, url: "" }, false), undefined);
  assert.match(wrongInRule({ ...form, url: "ntfy.sh/x" }, true) ?? "", /https/);
  assert.match(wrongInRule({ ...form, events: false, troubles: false }, true) ?? "", /Choose/);
  assert.equal(wrongInRule({ ...form, events: false, troubles: false, bookmarks: true }, true), undefined);
  assert.match(wrongInRule({ ...form, pause: "a while" }, true) ?? "", /minutes/);
});

test("a rule is told in one line", () => {
  const text = (r: Partial<Rule>) => summary({ name: "a", host: null, token: false, ...r }, (n) => n.toUpperCase(), (o) => (o === "person" ? "People" : o));
  assert.equal(text({ objects: ["person"], cameras: ["gate"], from: "22:00", to: "06:00" }), "People on GATE from 22:00 to 06:00");
  assert.equal(text({ zones: ["Drive"], troubles: true }), "Everything that is found in Drive · Failures");
  assert.equal(text({ events: false, troubles: true }), "Failures");
  assert.equal(text({ objects: ["person"], bookmarks: true }), "People on all cameras · Programs and cameras");
  assert.equal(text({ events: false, bookmarks: true, cameras: ["gate"], when: "home" }), "Programs and cameras on GATE when at home");
  assert.equal(text({ events: false, bookmarks: true, bookmark_texts: ["Doorbell", "Water"] }), "Doorbell, Water on all cameras");
  assert.equal(text({ when: "away" }), "Everything that is found on all cameras when away");
});

test("an alarm is about a group of cameras while nobody is there", () => {
  const form = { ...formOfAlarm(), url: "https://ntfy.sh/x", groups: ["Inside"] };
  assert.equal(wrongInRule(form, true), undefined);
  const patch = patchOfRule(form, place);
  assert.deepEqual([patch.alarm, patch.groups, patch.when, patch.objects], [true, ["Inside"], "away", ["person"]]);
  assert.deepEqual(trialOfRule(form, "UTC")?.groups, ["Inside"]);
  const rule: Rule = { name: "Alarm", host: null, token: false, alarm: true, groups: ["Inside"], when: "away" };
  assert.equal(summary(rule, (n) => n, (o) => o), "Alarm: Everything that is found in Inside when away");
  assert.match(summary({ ...rule, cameras: ["gate"] }, (n) => n, (o) => o), /in Inside and on gate/);
  assert.deepEqual([patchOfRule(formOfRule(), place).alarm, patchOfRule(formOfRule(), place).groups], [null, null]);
  const cameras = [{ name: "hall", groups: ["Inside"] }, { name: "gate", groups: [] }];
  assert.equal(isAboutNothing(rule, cameras), false);
  assert.equal(isAboutNothing({ ...rule, groups: ["Gone"] }, cameras), true, "it would be silent");
  assert.equal(isAboutNothing({ ...rule, groups: [], cameras: ["gate"] }, cameras), false);
  assert.equal(isAboutNothing({ ...rule, groups: undefined }, cameras), false, "all cameras");
});

test("only who comes in is told", () => {
  const form = formOfRule({ name: "phone", host: null, token: false, zones: ["Yard"], came_from: ["Street"] });
  assert.deepEqual(patchOfRule(form, place).came_from, ["Street"]);
  assert.deepEqual(trialOfRule(form, "UTC")?.came_from, ["Street"]);
  // Without a zone to go to it means nothing.
  assert.equal(patchOfRule({ ...form, zones: [] }, place).came_from, null);
  assert.equal(patchOfRule({ ...form, cameFrom: [] }, place).came_from, null);
  const text = summary({ name: "a", host: null, token: false, zones: ["Yard"], came_from: ["Street"] }, (n) => n, (o) => o);
  assert.equal(text, "Everything that is found from Street to Yard");
});

test("only some bookmarks are told about", () => {
  const form = formOfRule({ name: "phone", host: null, token: false, bookmarks: true, bookmark_texts: ["Doorbell"] });
  assert.deepEqual(patchOfRule(form, place).bookmark_texts, ["Doorbell"]);
  assert.equal(patchOfRule({ ...form, texts: [] }, place).bookmark_texts, null);
  assert.equal(patchOfRule({ ...form, bookmarks: false }, place).bookmark_texts, null);
  const marked = [
    { text: "water", source: "Sensor" },
    { text: "doorbell", source: "Front door" },
    { text: "Somebody at the shed", source: "eva" },
    { text: "Without a login", source: null },
    { text: "", source: "Sensor" },
  ];
  assert.deepEqual(wordsToChoose(["Doorbell"], ["Person", "Doorbell"], marked, ["eva"]), ["Doorbell", "Person", "water"]);
  const many = Array.from({ length: 50 }, (_, i) => ({ text: `${i} degrees`, source: "Sensor" }));
  const words = wordsToChoose(["Doorbell"], [], many, []);
  assert.ok(words.length === 12 && words.includes("Doorbell"));
});

test("a summary of the day has its own time and can be all that is sent", () => {
  const form = { ...formOfRule(), name: "phone", url: "https://ntfy.sh/x" };
  assert.equal(patchOfRule(form, place).daily, null);
  const only = { ...form, events: false, troubles: false, daily: true };
  assert.equal(wrongInRule(only, true), undefined);
  assert.equal(patchOfRule(only, place).daily, "07:00");
  assert.match(wrongInRule({ ...only, dailyAt: "" }, true) ?? "", /time/);
  assert.equal(formOfRule({ name: "a", host: null, token: false, daily: "21:15" }).dailyAt, "21:15");
  const text = (r: Partial<Rule>) => summary({ name: "a", host: null, token: false, daily: "07:00", ...r }, (n) => n.toUpperCase(), (o) => o);
  assert.equal(text({ objects: ["person"], cameras: ["gate"] }), "person on GATE · Summary at 07:00");
  assert.equal(text({ events: false, objects: ["person"], cameras: ["gate"] }), "Summary of person on GATE at 07:00");
  assert.equal(text({ events: false }), "Summary at 07:00");
});

test("a topic cannot be guessed", () => {
  const topic = secretTopic(new Uint8Array([0, 31, 32, 255]));
  assert.equal(topic, "ninelives-a9a9");
});

test("only what decides about events is tried on the past", () => {
  const form = formOfRule({ name: "phone", host: "ntfy.sh", token: true, from: "22:00", to: "06:00", when: "away" });
  const wanted = trialOfRule(form, "Europe/Prague");
  assert.deepEqual([wanted?.from, wanted?.timezone, wanted?.pause_s], ["22:00", "Europe/Prague", 60]);
  assert.ok(!["url", "token", "name", "when"].some((k) => k in (wanted ?? {})));
  assert.equal(trialOfRule({ ...form, pause: "soon" }, "UTC"), undefined);
  assert.equal(trialOfRule({ ...form, events: false }, "UTC"), undefined);
});

test("a rule for speed is kept, checked and told", () => {
  const form = formOfRule({ name: "phone", host: null, token: false, objects: ["car"], min_kmh: 50 });
  assert.equal(patchOfRule(form, place).min_kmh, 50);
  assert.equal(trialOfRule(form, "UTC")?.min_kmh, 50);
  assert.equal(patchOfRule({ ...form, fast: " " }, place).min_kmh, null);
  assert.equal("min_kmh" in (trialOfRule({ ...form, fast: "" }, "UTC") ?? {}), false);
  for (const fast of ["fast", "0", "301"]) {
    assert.match(wrongInRule({ ...form, fast }, false) ?? "", /speed/);
    assert.equal(trialOfRule({ ...form, fast }, "UTC"), undefined);
  }
  // It would stay silent for ever.
  assert.match(wrongInRule({ ...form, objects: ["person"] }, false) ?? "", /vehicles/);
  for (const objects of [[], ["person", "bicycle"]] as (typeof form.objects)[]) assert.equal(wrongInRule({ ...form, objects }, false), undefined);
  // The summary of the day is limited as well, other messages are not.
  const day = { ...form, events: false, daily: true };
  assert.match(wrongInRule({ ...day, fast: "fast" }, false) ?? "", /speed/);
  assert.equal(patchOfRule(day, place).min_kmh, 50);
  const troubles = { ...form, events: false, troubles: true, fast: "500" };
  assert.equal(wrongInRule(troubles, false), undefined);
  assert.equal(patchOfRule(troubles, place).min_kmh, null);
  const text = summary({ name: "a", host: null, token: false, min_kmh: 50 }, (n) => n, (o) => o);
  assert.match(text, /at 50 km\/h or faster/);
});
