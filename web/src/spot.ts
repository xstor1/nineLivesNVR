/** Something that was drawn around in a picture, to find what looks like it. */

/** This browser remembers the picture. The address only says where it is from. */
const NAME = "spot:";
const known = new Map<string, string>();

export const spotName = (camera: string, ms: number): string => `${camera}@${Math.floor(ms)}`;

export function keepSpot(name: string, url: string): void {
  known.set(name, url);
  try {
    sessionStorage.setItem(NAME + name, url);
  } catch {
    // Full or forbidden: then it is known until the page is loaded again.
  }
}

export function spotPicture(name: string): string | undefined {
  try {
    return known.get(name) ?? sessionStorage.getItem(NAME + name) ?? undefined;
  } catch {
    return undefined;
  }
}

export function spotFrom(name: string): { camera: string; ms: number } | undefined {
  const [, camera, ms] = /^([\w-]+)@(\d{1,15})$/.exec(name) ?? [];
  return camera && ms ? { camera, ms: Number(ms) } : undefined;
}

/** The bytes of a `data:` address. Fetching it is not allowed by the page's own rules. */
export function bytesOf(url: string): Uint8Array<ArrayBuffer> {
  const text = atob(url.slice(url.indexOf(",") + 1));
  return Uint8Array.from(text, (c) => c.charCodeAt(0));
}
