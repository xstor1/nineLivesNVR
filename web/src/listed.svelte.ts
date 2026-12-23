/** The list of events as it was left, so that coming back from a video leads to the same place. */

import type { Found } from "./api.ts";

export interface Listed {
  query: string;
  events: Found[];
  next: string | null;
  /** Found by words in descriptions. */
  described: Found[];
  /** Visits that were taken apart. */
  apart: ReadonlySet<number>;
}

// The camera appears before the list is gone, so it has to notice that this changes.
let kept = $state.raw<Listed>();
export const keepList = (list: Listed | undefined): void => {
  kept = list;
};
export const keptList = (query: string): Listed | undefined => (kept?.query === query ? kept : undefined);
