/** What people who log in may see. */

import type { Camera } from "./api.ts";

export const toggled = (list: string[], name: string): string[] => (list.includes(name) ? list.filter((n) => n !== name) : [...list, name]);

/** Cameras that are gone stay in the list, but nobody can see them. */
export function sightOf(seen: string[] | null, cameras: Pick<Camera, "name" | "title">[]): string {
  if (!seen) return "All cameras";
  const known = cameras.filter((c) => seen.includes(c.name));
  if (!known.length) return "No camera";
  return known.length === 1 && known[0] ? known[0].title : `${known.length} of ${cameras.length} cameras`;
}
