/** Pictures of single moments, to look through a recording quickly. */

import type { Range } from "./time.ts";

export interface Glimpse {
  camera: string;
  covers: Range;
  url: string;
}

/** Some 1 MB each. */
export const MOST = 60;
/** The video of the open camera needs the connection, too. */
const AT_ONCE = 2;

let running = 0;
const waiting: (() => void)[] = [];

/** Runs only a few of many at the same time, in the order they came. */
export async function inTurn<T>(work: () => Promise<T>): Promise<T> {
  if (running >= AT_ONCE) await new Promise<void>((next) => waiting.push(next));
  else running++;
  try {
    return await work();
  } finally {
    // Whoever waits takes this place.
    const next = waiting.shift();
    if (next) next();
    else running--;
  }
}

/** Those used last, so that going back and forth does not load them again. */
export class Glimpses {
  #list: Glimpse[] = [];
  #forget: (url: string) => void;
  constructor(forget: (url: string) => void) {
    this.#forget = forget;
  }

  find(camera: string, ms: number): Glimpse | undefined {
    const place = this.#list.findIndex((g) => g.camera === camera && g.covers[0] <= ms && ms < g.covers[1]);
    if (place < 0) return undefined;
    const [found] = this.#list.splice(place, 1);
    if (found) this.#list.push(found);
    return found;
  }

  /** Returns the one to use. Two may ask for the same at once, and what the first got must stay. */
  add(glimpse: Glimpse): Glimpse {
    const same = this.#list.find(
      (g) => g.camera === glimpse.camera && g.covers[0] === glimpse.covers[0] && g.covers[1] >= glimpse.covers[1],
    );
    if (same) {
      this.#forget(glimpse.url);
      return same;
    }
    // One that was still being recorded covers more now. The old one may be on the page.
    this.#list.push(glimpse);
    const gone = this.#list.length > MOST ? this.#list.shift() : undefined;
    if (gone) this.#forget(gone.url);
    return glimpse;
  }
}
