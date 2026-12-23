/** The menu on the left, which on a phone has to be opened. */
export const menu = $state({
  open: false,
  /** A page with unsaved changes asks here first. */
  mayLeave: (): boolean => true,
});
