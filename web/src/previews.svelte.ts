/** The choice of moving pictures, shared by all pages. */

import { getPreviews, type Previews, storePreviews } from "./previews.ts";

export const previews = $state<{ choice: Previews; /** This computer cannot play everything. */ weak: boolean }>({
  choice: getPreviews(),
  weak: false,
});

export function choosePreviews(choice: Previews): void {
  previews.choice = choice;
  previews.weak = false;
  storePreviews(choice);
}
