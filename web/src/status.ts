/** What the state of the system means in one sentence. */

import type { Camera, Overview } from "./api.ts";
import { OBJECTS } from "./events.ts";
import { dayName, moment } from "./time.ts";

/** Trying again after a failure is still a failure for the person who watches. */
export const isOffline = (c: Camera): boolean =>
  c.state !== "recording" && (c.state === "waiting" || c.error !== null);

/** Pictures come, but they do not reach the disk. */
const isUnsaved = (c: Camera): boolean => c.state === "recording" && c.error !== null;

const isDamaged = (c: Camera): boolean => c.damaged && !isOffline(c) && !isUnsaved(c);

/** What to write instead of the picture or beside the name; empty if all is well. */
export const trouble = (c: Camera, now: number): string =>
  isOffline(c) ? offlineSince(c, now) : isUnsaved(c) ? "Not being saved" : isDamaged(c) ? "Damaged picture" : "";

/** When the last picture came, as far as anybody knows. */
export const lastSeen = (c: Camera): number | null => c.last_frame_ms ?? c.newest_ms;

export function offlineSince(c: Camera, now: number): string {
  const seen = lastSeen(c);
  return seen === null ? "No picture yet" : `Offline since ${moment(seen, now)}`;
}

/** Cameras that seem to be covered or turned. Of others something worse is told. */
export const unusual = (list: Camera[]): Camera[] =>
  list.filter((c) => typeof c.detect?.unusual_ms === "number" && trouble(c, 0) === "");

export function unusualTitle(list: Camera[]): string {
  const [first, second] = unusual(list);
  if (!first) return "";
  return second ? `${unusual(list).length} cameras may be covered or turned` : `${first.title} may be covered or turned`;
}

/** What the camera sees right now, such as "Person, car". */
export const present = (c: Camera): string =>
  (c.detect?.present ?? []).map((o, i) => (i ? OBJECTS[o][0].toLowerCase() : OBJECTS[o][0])).join(", ");

/** The cameras of some groups; all of them if nobody belongs to any. */
export function inGroups(list: Camera[], groups: string[]): Camera[] {
  const some = list.filter((c) => c.groups.some((g) => groups.includes(g)));
  return some.length === 0 ? list : some;
}

export interface Summary {
  title: string;
  detail: string;
  /** Something needs attention. */
  bad: boolean;
  /** The camera to look at, if it is just one. */
  camera?: Camera;
}

const cameras = (n: number) => (n === 1 ? "1 camera" : `${n} cameras`);

export function summary({ cameras: list, recorder }: Overview): Summary {
  if (list.length === 0) {
    return { title: "No cameras yet", detail: "Add the first one, or take them over from Frigate.", bad: false };
  }
  if (!recorder.running) {
    return { title: "Not recording", detail: "Live view still works.", bad: true };
  }
  const failed = list.filter((c) => isOffline(c) || isUnsaved(c));
  const what = failed.every(isOffline) ? "offline" : "not recording";
  const recording = list.filter((c) => c.state === "recording" && !isUnsaved(c)).length;
  const [first, second] = failed;
  const damaged = list.filter(isDamaged);
  if (!first && damaged[0]) {
    const one = damaged.length === 1;
    return {
      title: `${one ? damaged[0].title : cameras(damaged.length)} ${one ? "has" : "have"} a damaged picture`,
      detail: "It is recorded, but data gets lost on the way. Check the cable or Wi-Fi.",
      bad: true,
      camera: one ? damaged[0] : undefined,
    };
  }
  if (!first) {
    const rest = list.length - recording;
    if (rest > 0) {
      return { title: `Connecting to ${cameras(rest)}`, detail: others(recording), bad: false };
    }
    const title =
      recording === 1
        ? `${list[0]?.title} is recording`
        : `${recording === 2 ? "Both" : `All ${recording}`} cameras are recording`;
    return { title, detail: "", bad: false };
  }
  const title =
    failed.length === 1
      ? `${first.title} is ${what}`
      : failed.length === 2 && second
        ? `${first.title} and ${second.title} are ${what}`
        : `${failed.length} cameras are ${what}`;
  return {
    title,
    detail: recording ? others(recording) : "Nothing is being recorded.",
    bad: true,
    camera: failed.length === 1 ? first : undefined,
  };
}

function others(recording: number): string {
  if (recording === 0) return "";
  return recording === 1 ? "The other camera is recording." : `The other ${recording} cameras are recording.`;
}

/** How far back it is possible to look. */
export function history(list: Camera[], now: number): string {
  const oldest = list.map((c) => c.oldest_ms).filter((t) => t !== null);
  if (oldest.length === 0) return "";
  return `Recordings go back to ${dayName(Math.min(...oldest), now)}.`;
}
