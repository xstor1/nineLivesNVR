/** The time of the server, because recordings are named by it. */

let skew = 0;
export const time = $state({ now: Date.now() });

export function setServerTime(ms: number): void {
  // Small differences are only the way through the network.
  const difference = ms - Date.now();
  skew = Math.abs(difference) > 1500 ? difference : 0;
}

export function runClock(): () => void {
  const timer = setInterval(() => (time.now = Date.now() + skew), 1000);
  return () => clearInterval(timer);
}
