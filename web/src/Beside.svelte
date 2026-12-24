<script lang="ts">
  /** One of several cameras that play the same time. It follows a clock that is not its own. */
  import { untrack } from "svelte";
  import Glimpse from "./Glimpse.svelte";
  import Moment from "./Moment.svelte";
  import Player from "./Player.svelte";
  import { type Range, recordedAt } from "./time.ts";
  import { playsAt, steer } from "./together.ts";
  import Zoomed from "./Zoomed.svelte";

  interface Props {
    camera: string;
    title: string;
    /** It plays. The others only show a picture now and then. */
    plays: boolean;
    ranges: Range[];
    /** Where packets were lost, so that the picture stands still or falls apart. */
    damaged: Range[];
    /** The time that all of them show. */
    clock: number;
    /** Somebody went there. A new object moves the player even to the same time. */
    target: { ms: number };
    /** The clock runs. */
    running: boolean;
    speed: number;
    /** The moment under the finger on the time bar. */
    preview?: number;
    /** The others wait until it has loaded its video. */
    onstall: (stalled: boolean) => void;
  }
  let { camera, title, plays, ranges, damaged, clock, target, running, speed, preview, onstall }: Props = $props();

  /** A player that has just jumped needs some time to arrive. */
  const REST = 4000;

  const recorded = $derived(playsAt(ranges, clock));
  const video = $derived(recorded && plays);
  // svelte-ignore state_referenced_locally
  let own = $state.raw(target);
  let stalled = $state(false);
  /** It has nothing to show for its place yet. */
  let empty = $state(true);
  /** It is ahead and stands still until the clock comes here. */
  let until = $state<number>();
  let factor = $state(1);
  let jumped = 0;

  function go(to: { ms: number }) {
    own = to;
    until = undefined;
    factor = 1;
    empty = true;
    jumped = performance.now();
  }
  function stall(yes: boolean) {
    if (stalled === yes) return;
    stalled = yes;
    onstall(yes);
  }
  // After a time without a recording the player is a new one and begins where the clock is.
  $effect.pre(() => {
    const begins = video;
    untrack(() => (begins ? go({ ms: clock }) : stall(false)));
  });
  $effect.pre(() => {
    const to = target;
    untrack(() => go(to));
  });
  $effect(() => () => untrack(() => stall(false)));
  $effect(() => {
    if (until !== undefined && clock >= until) until = undefined;
  });
  function heard(ms: number) {
    empty = false;
    if (!running || stalled || until !== undefined) return;
    const now = clock;
    const what = steer((ms - now) / 1000, speed);
    if (what === "wait") until = ms;
    else if (what !== "seek") factor = what;
    else if (performance.now() - jumped > REST) go({ ms: now });
  }
</script>

<Zoomed tile>
  {#if video}
    <Player
      {camera}
      target={own}
      playing={(running || stalled) && until === undefined}
      speed={speed * factor}
      sound={false}
      ontime={heard}
      onend={() => performance.now() - jumped > REST && go({ ms: clock })}
      onmissing={() => stall(false)}
      onstall={stall}
    />
  {/if}
  {#if recorded && !plays && preview === undefined}<Moment {camera} at={clock} contain />
  {:else if preview !== undefined || (recorded && empty)}<Glimpse {camera} at={preview ?? clock} />
  {:else if !recorded}<p>No recording at this time</p>{/if}
</Zoomed>
<span class="name">{title}{#if recorded && recordedAt(damaged, preview ?? clock)}, <span role="status">video damaged</span>{/if}</span>

<style>
  p {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    padding: 16px;
    color: #a9a9b2;
    text-align: center;
  }
  .name {
    position: absolute;
    bottom: 8px;
    left: 8px;
    max-width: calc(100% - 16px);
    overflow: hidden;
    padding: 3px 9px;
    border-radius: 7px;
    background: rgb(17 17 19 / 0.72);
    color: #f2f2f3;
    font-size: 13px;
    line-height: 18px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
