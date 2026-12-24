<script lang="ts">
  /** A small picture of a camera at some moment of the past, following it without haste. */
  import Cat from "./Cat.svelte";
  import { glimpse } from "./Glimpse.svelte";
  import { untrack } from "svelte";
  import { due, inTurn } from "./glimpses.ts";

  /** With `contain` nothing of the picture is cut off. */
  let { camera, at, contain = false }: { camera: string; at: number; contain?: boolean } = $props();

  /** Pictures of the same few seconds are the same. */
  const SAME = 5000;
  /** Whoever drags the time bar wants to see where it stops. */
  const REST = 250;
  /** A recording that plays is somewhere else before that. */
  const STANDS = 1500;

  let seen = $state(false);
  let url = $state<string>();
  let missing = $state(false);
  const round = (ms: number) => Math.floor(ms / SAME) * SAME;
  let wanted = $state(untrack(() => round(at)));
  let kept = untrack(() => ({ ms: at, last: at, since: performance.now() }));
  $effect(() => {
    const ms = at;
    const show = () => {
      kept = { ms, last: ms, since: performance.now() };
      wanted = round(ms);
    };
    if (due(kept, ms, performance.now())) show();
    kept.last = ms;
    // Where it stands still, the picture has to be right.
    const timer = setTimeout(show, STANDS);
    return () => clearTimeout(timer);
  });

  /** Pictures outside of the list are not loaded. */
  const visible = (node: HTMLElement) => {
    const watch = new IntersectionObserver(([entry]) => (seen = entry?.isIntersecting ?? false), { rootMargin: "80px" });
    watch.observe(node);
    return () => watch.disconnect();
  };

  /** The overview comes every few seconds, mostly with the same name. */
  const same = $derived(camera);
  $effect(() => {
    if (!seen) return;
    const [name, ms] = [same, wanted];
    let active = true;
    const timer = setTimeout(async () => {
      const found = await inTurn(() => (active ? glimpse(name, ms) : Promise.resolve(undefined))).catch(() => undefined);
      if (!active) return;
      url = found;
      missing = !found;
    }, REST);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  });
</script>

<div class={{ contain }} {@attach visible}>
  {#if url}
    <!-- Phones show the first picture only of a video that plays. -->
    <video src={url} muted autoplay playsinline aria-hidden="true"></video>
  {:else if missing}
    <Cat size={32} asleep />
    <p class="small">No recording</p>
  {/if}
</div>

<style>
  div {
    position: relative;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 4px;
    width: 100%;
    height: 100%;
    background: var(--fill);
    --behind: var(--fill);
    color: var(--mute);
  }
  video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .contain {
    position: absolute;
    background: #18181a;
    color: #a9a9b2;
  }
  .contain video {
    object-fit: contain;
  }
</style>
