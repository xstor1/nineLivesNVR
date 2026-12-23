/** The menu on the left, which on a phone has to be opened. */
export const menu = $state({
  open: false,
  /** The field that leads everywhere, and the list of keys. */
  finder: false,
  keys: false,
  /** Home, away and a pause of messages. */
  mode: false,
  /** What a page with unsaved changes asks before somebody goes to this address. Empty if nothing would be lost. */
  unsaved: (_to: string): string => "",
});

export const nothing = (): string => "";

/** Asks at most once whether changes may be lost. */
export function mayLeave(to: string): boolean {
  const question = menu.unsaved(to);
  if (!question) return true;
  if (!confirm(question)) return false;
  menu.unsaved = nothing;
  return true;
}
