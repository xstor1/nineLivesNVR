/** The choice of groups is in the address, so every screen keeps its own. */

export function groupLink(page: "home" | "wall", groups: string[]): string {
  const query = new URLSearchParams(groups.map((g) => ["group", g]));
  return `#${page}${groups.length ? `?${query}` : ""}`;
}

/** Up to this many groups are buttons, more of them become a list. */
export const MOST_BUTTONS = 5;

export const toggled = (chosen: string[], group: string): string[] =>
  chosen.includes(group) ? chosen.filter((g) => g !== group) : [...chosen, group];

/** What the closed list says. */
export function chosenText(chosen: string[]): string {
  if (!chosen.length) return "All groups";
  return chosen.length < 3 ? chosen.join(", ") : `${chosen.length} groups`;
}
