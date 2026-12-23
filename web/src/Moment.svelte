<script lang="ts">
  /** A small picture of a camera at some moment of the past, following it without haste. */
  import Cat from "./Cat.svelte";
  import { glimpse } from "./Glimpse.svelte";
  import { inTurn } from "./glimpses.ts";

  /** With `contain` nothing of the picture is cut off. */
  let { camera, at, contain = false }: { camera: string; at: number; contain?: boolean } = $props();

  /** One picture is large, so a playing recording asks only so often. */
  const EVERY = 5000;
  /** Whoever drags the time bar wants to see where it stops. */
  const REST = 250;

  let seen = $state(false);
  let url = $state<string>();
  let missing = $state(false);
  const wanted = $derived(Math.floor(at / EVERY) * EVERY);

  /** Pictures outside of the list are not loaded. */
  const visible = (node: HTMLElement) => {
    const watch = new IntersectionObserver(([entry]) => (seen = entry?.isIntersecting ?? false), { rootMargin: "80px" });
    watch.observe(node);
    return () => watch.disconnect();
  };

  $effect(() => {
    if (!seen) return;
    const [name, ms] = [camera, wanted];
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
