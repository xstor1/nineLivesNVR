import assert from "node:assert/strict";
import { test } from "node:test";
import type { Found, Overview } from "./api.ts";
import { alone, countText, isAddress, rehearsalText, wrongInWeek } from "./home.ts";
import { DAY, HOUR, MINUTE } from "./time.ts";

const NOW = new Date(2026, 11, 23, 17).getTime();
type Mode = NonNullable<Overview["mode"]>;
const mode = (more: Partial<Mode>): Mode => ({
  away: false,
  since_ms: 0,
  quiet_until_ms: null,
  matters: true,
  by: "phones",
  left_ms: null,
  past_ms: null,
  ...more,
});

test("the time without anybody at home is told once", () => {
  const back = mode({ past_ms: [NOW - 8 * HOUR, NOW - HOUR] });
  assert.deepEqual(alone(back, NOW, 0), { range: [NOW - 8 * HOUR, NOW - HOUR], over: true });
  assert.equal(alone(back, NOW, NOW - HOUR), undefined);
  assert.equal(alone(back, NOW + DAY, 0), undefined);
  assert.equal(alone(mode({ past_ms: [NOW - 5 * MINUTE, NOW] }), NOW, 0), undefined);
  assert.equal(alone(null, NOW, 0), undefined);
  assert.deepEqual(alone({ ...back, matters: false }, NOW, 0)?.over, true, "the switch is there without any message too");
});

test("whoever is away sees what is new since they looked", () => {
  const away = mode({ away: true, since_ms: NOW - 2 * HOUR, left_ms: NOW - 3 * HOUR });
  assert.deepEqual(alone(away, NOW, 0), { range: [NOW - 3 * HOUR, NOW], over: false });
  assert.deepEqual(alone(away, NOW, NOW - HOUR)?.range, [NOW - HOUR, NOW]);
  assert.equal(alone(away, NOW, NOW - MINUTE), undefined);
});

test("events are counted by kind", () => {
  const events = ["car", "person", "person"].map((object) => ({ object }) as Found);
  assert.equal(countText(events), "people 2×, car 1×");
});

test("a rehearsal says how much it would be", () => {
  const title = (name: string) => name.toUpperCase();
  const past = { count: 210, since_ms: NOW - 7 * DAY, cameras: [["yard", 200], ["gate", 10]] as [string, number][], latest: [] };
  assert.deepEqual(rehearsalText(past, "always", NOW, title), {
    text: "In the last 7 days it would have sent 210 messages, about 30 a day. Most are from YARD.",
    hint: "That is a lot. Choose fewer cameras, a zone or some hours, or a longer pause.",
  });
  const few = rehearsalText({ ...past, count: 0, cameras: [] }, "away", NOW, title);
  assert.equal(few.text, "In the last 7 days it would have sent nothing if nobody had been at home.");
  assert.match(rehearsalText({ ...past, since_ms: null }, "always", NOW, title).text, /^Nothing has happened/);
  const one = rehearsalText({ ...past, count: 1, since_ms: NOW - 2 * HOUR, cameras: [["yard", 1]] }, "always", NOW, title);
  assert.equal(one.text, "In the time since 15:00 it would have sent 1 message.");
  assert.equal(one.hint, undefined);
});

test("a plan needs days and two times", () => {
  assert.equal(wrongInWeek([{ days: [0], from: "22:00", to: "06:00" }]), undefined);
  assert.ok(wrongInWeek([{ days: [], from: "22:00", to: "06:00" }]));
  assert.ok(wrongInWeek([{ days: [1], from: "", to: "06:00" }]));
  assert.ok(wrongInWeek([{ days: [1], from: "06:00", to: "06:00" }]));
});

test("the address of a phone is four numbers with dots", () => {
  assert.ok([" 192.168.1.20 ", "10.0.0.1"].every(isAddress));
  assert.ok(!["", "Anna", "192.168.1", "192.168.1.", "192.168.1.256", "fe80::1", "aa:bb:cc:dd:ee:ff", "192.168.1.20:80"].some(isAddress));
});
