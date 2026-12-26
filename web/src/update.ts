/** A newer version of the program: how it stands, in words. Without a browser. */

import { clock, moment } from "./time.ts";

export type UpdateState =
  | { possible: false; version: string | null }
  | {
      possible: true;
      version: string | null;
      now_ms: number;
      newest: string | null;
      /** Changes that do not run here yet, and what they are called. */
      count: number;
      news: string[];
      looked_ms: number | null;
      /** Why it could not be looked. */
      problem: string | null;
      running_ms: number | null;
      /** Since when somebody waits for the helper to begin. */
      asked_ms: number | null;
      looking_ms: number | null;
      ended_ms: number | null;
      failed: string | null;
    };

/** The helper begins at once. After this long it does not hear. */
const DEAF_MS = 30_000;

export type Step = "none" | "done" | "running" | "deaf" | "new" | "newest" | "unknown";
/** `before` is the version that this page belongs to. */
export function stepOf(s: UpdateState, before: string | null): Step {
  // The new version answers before it is known whether it records.
  if (s.possible && s.running_ms !== null) return "running";
  if (s.version !== before) return "done";
  if (!s.possible) return "none";
  const waiting = s.asked_ms ?? s.looking_ms;
  if (waiting !== null && s.now_ms - waiting > DEAF_MS) return "deaf";
  if (s.asked_ms !== null) return "running";
  if (s.count > 0) return "new";
  return s.newest ? "newest" : "unknown";
}

export function told(s: UpdateState, step: Step, now: number): string {
  if (!s.possible) return "";
  switch (step) {
    case "running":
      return `The new version is being built${s.running_ms ? ` since ${clock(s.running_ms)}` : ""}. That can take half an hour, and recording goes on. You can leave this page.`;
    case "deaf":
      return "The helper on the server does not answer. Run the command from the installation once more there.";
    case "new":
      return s.count === 1 ? "There is a newer version with one change:" : `There is a newer version with ${s.count} changes:`;
    case "newest":
      return `This is the newest one.${s.looked_ms ? ` Looked ${moment(s.looked_ms, now)}.` : ""}`;
    default:
      return "It is not known yet whether there is a newer one.";
  }
}
