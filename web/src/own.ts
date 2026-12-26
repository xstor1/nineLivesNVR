/** What cameras notice themselves. */

import type { Camera } from "./api.ts";
import { when } from "./time.ts";

/** As the bookmarks are called. */
export const OWN_EVENTS = {
  doorbell: "Doorbell",
  person: "Person",
  vehicle: "Vehicle",
  animal: "Animal",
  motion: "Motion",
  line: "Line crossed",
  area: "Something in the area",
  sound: "Sound",
  input: "Alarm input",
  covered: "Camera covered",
};
export type OwnEvent = keyof typeof OWN_EVENTS;

/** What a camera says that it can tell. */
export function offered(events: OwnEvent[]): string {
  if (!events.length) return "The camera does not say what it can tell. Choose something and see whether it arrives.";
  return `It says that it can tell: ${events.map((e) => OWN_EVENTS[e]).join(", ")}.`;
}

/** How the listening goes. */
export function heard(own: NonNullable<Camera["own_events"]>, now: number): string {
  const last = own.last ? ` Last: ${OWN_EVENTS[own.last[0]]} ${when(own.last[1], now)}.` : "";
  if (own.error) return `It does not tell anything now: ${own.error}.${last}`;
  if (!own.on) return `Connecting…${last}`;
  return `The camera is connected.${last || " It has not told anything yet."}`;
}
