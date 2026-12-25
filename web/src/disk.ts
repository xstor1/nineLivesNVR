/** Disks that begin to fail. */

import type { System } from "./api.ts";
import { when } from "./time.ts";

const FAULTS = {
  timeout: "it did not answer in time",
  media: "it could not read or write a part of it",
  link: "what it sent was broken, which is often the cable",
  files: "its file system has an error",
};
/** What is wrong with a disk, and what to do. */
export function failing({ count, last_ms, kind }: NonNullable<System["disks"][number]["faults"]>, now: number): string {
  const much = count === 1 ? "One error" : `${count} errors, the last`;
  return `${much} ${when(last_ms, now)}: ${FAULTS[kind]}. Copy what matters to another disk, check the cable, and have the disk tested.`;
}
