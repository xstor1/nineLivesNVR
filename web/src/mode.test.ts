import assert from "node:assert/strict";
import { test } from "node:test";
import { type Mode, modeName, modeText, morning, PAUSES } from "./mode.ts";
import { DAY } from "./time.ts";

const at = (day: number, h: number, m = 0) => new Date(2026, 11, day, h, m).getTime();
const mode = (more: Partial<Mode> = {}): Mode => ({
  away: false,
  since_ms: 0,
  quiet_until_ms: null,
  matters: true,
  by: "hand",
  left_ms: null,
  past_ms: null,
  ...more,
});

test("morning is the next one", () => {
  assert.equal(morning(at(5, 22)), at(6, 7));
  assert.equal(morning(at(5, 3)), at(5, 7));
  assert.equal(morning(at(5, 7)), at(6, 7));
  for (const [title, until] of PAUSES) {
    const length = until(at(5, 12)) - at(5, 12);
    assert.ok(length > 0 && length <= DAY, title);
  }
});

test("the menu tells the state in a word", () => {
  const now = at(5, 22);
  assert.equal(modeName(mode(), now), "At home");
  assert.equal(modeName(mode({ away: true }), now), "Away");
  assert.equal(modeName(mode({ matters: false, away: true }), now), "Away");
  assert.equal(modeName(mode({ away: true, quiet_until_ms: at(6, 7) }), now), "Paused");
  assert.equal(modeName(mode({ quiet_until_ms: now }), now), "At home");
});

test("a pause says when it ends and what still comes", () => {
  const now = at(5, 22);
  assert.equal(modeText(mode({ quiet_until_ms: at(6, 7) }), now), "No messages about events until 07:00 tomorrow. Failures are still told.");
  assert.match(modeText(mode({ quiet_until_ms: at(5, 23) }), now), /until 23:00\. /);
  assert.match(modeText(mode(), now), /as they are set up/);
  assert.match(modeText(mode({ matters: false }), now), /No message depends on it yet/);
});
