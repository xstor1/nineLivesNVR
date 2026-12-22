/** Which of the small pictures move, so that a computer can show many cameras. */

export const PREVIEWS = ["auto", "all", "still"] as const;
export type Previews = (typeof PREVIEWS)[number];

const KEY = "previews";
/** So many pictures any computer can play at once. */
const EASY = 9;
/** A picture keeps moving for this long after the last motion. */
const AFTER_MOTION_MS = 10_000;

export interface Tile {
  /** Pictures on the page. */
  count: number;
  /** When the analysis saw motion for the last time, by the clock of the server. */
  motion_ms: number | undefined;
  now_ms: number;
  /** Somebody points at it. */
  pointed: boolean;
}

/** Pictures that do not move are renewed with every key frame, which is once in a second or a few. */
export function moves(previews: Previews, weak: boolean, tile: Tile): boolean {
  if (tile.pointed || previews === "all") return true;
  if (previews === "still") return false;
  if (tile.count <= EASY && !weak) return true;
  return tile.motion_ms !== undefined && tile.now_ms - tile.motion_ms < AFTER_MOTION_MS;
}

/** Whether so many pictures were lost that the computer has too much to do. */
export const isTooMuch = (shown: number, dropped: number): boolean => shown + dropped >= 50 && dropped > (shown + dropped) / 5;

export function getPreviews(): Previews {
  try {
    return PREVIEWS.find((p) => p === localStorage.getItem(KEY)) ?? "auto";
  } catch {
    return "auto";
  }
}

export function storePreviews(previews: Previews): void {
  try {
    localStorage.setItem(KEY, previews);
  } catch {
    // Private windows may forbid it. The choice then lasts until the page closes.
  }
}
