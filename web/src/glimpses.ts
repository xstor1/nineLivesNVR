/** Pictures of single moments, to look through a recording quickly. */

import type { Range } from "./time.ts";

export interface Glimpse {
  camera: string;
  covers: Range;
  url: string;
}

/** Some 1 MB each. */
const MOST = 40;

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

  add(glimpse: Glimpse): void {
    // One that was still being recorded covers more now.
    const same = this.#list.findIndex((g) => g.camera === glimpse.camera && g.covers[0] === glimpse.covers[0]);
    const old = same < 0 ? undefined : this.#list.splice(same, 1)[0];
    this.#list.push(glimpse);
    const gone = this.#list.length > MOST ? this.#list.shift() : undefined;
    for (const g of [old, gone]) if (g) this.#forget(g.url);
  }
}
