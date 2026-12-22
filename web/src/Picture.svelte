<script lang="ts">
  /** Small live picture of a camera, or the reason why there is none. */
  import type { Camera } from "./api.ts";
  import Cat from "./Cat.svelte";
  import type { LiveState } from "./live.ts";
  import LiveVideo from "./LiveVideo.svelte";
  import { time } from "./now.svelte.ts";
  import { previews } from "./previews.svelte.ts";
  import { moves } from "./previews.ts";
  import { isOffline, offlineSince } from "./status.ts";

  interface Props {
    camera: Camera;
    /** Too small for words. */
    tiny?: boolean;
    /** Pictures on the page. */
    count?: number;
    contain?: boolean;
  }
  let { camera, tiny = false, count = 1, contain = false }: Props = $props();
  let shown = $state(false);
  let status = $state<LiveState>("loading");
  const offline = $derived(isOffline(camera));
  // Unusual shapes are shown whole, everything else fills the tile.
  const ratio = $derived(camera.height ? camera.width / camera.height : 16 / 9);
  const whole = $derived(contain || ratio < 1.2 || ratio > 2);
  let pointed = $state(false);
  const moving = $derived(
    moves(previews.choice, previews.weak, { count, motion_ms: camera.detect?.motion_ms, now_ms: time.now, pointed }),
  );
  const reason = $derived(
    offline
      ? offlineSince(camera, time.now)
      : status === "unsupported"
        ? "This browser cannot show the picture"
        : status === "unavailable"
          ? "No live picture"
          : "",
  );
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div onpointerenter={() => (pointed = true)} onpointerleave={() => (pointed = false)}>
  {#if !offline}
    <LiveVideo camera={camera.name} contain={whole} ratio={camera.height ? ratio : undefined} {moving} bind:shown bind:status />
  {/if}
  {#if offline || (!shown && reason)}
    <Cat size={tiny ? 28 : 40} asleep />
    {#if !tiny}<p class={{ red: offline }}>{reason}</p>{/if}
  {/if}
</div>

<style>
  div {
    position: relative;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 8px;
    width: 100%;
    height: 100%;
    padding: 4px;
    overflow: hidden;
    background: var(--fill);
    --behind: var(--fill);
    color: var(--mute);
  }
  p {
    font-weight: 500;
    line-height: 20px;
    text-align: center;
  }
</style>
