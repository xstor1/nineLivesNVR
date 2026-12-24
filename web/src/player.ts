/** What to do about a recording that cannot be loaded. */

/** What the page says, and whether to look for another recording. `status` is missing if the server did not answer. */
export function failure(status: number | undefined): { text: string; missing: boolean } {
  const missing = status === 404;
  return { text: missing ? "Nothing was recorded at this time." : "The recording cannot be played.", missing };
}
