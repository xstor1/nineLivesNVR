<script lang="ts">
  import { untrack } from "svelte";
  import { type Live, type LiveState, watch } from "./live.ts";
  import { previews } from "./previews.svelte.ts";
  import { isTooMuch } from "./previews.ts";

  interface Props {
    camera: string;
    /** The full picture instead of the small one. */
    full?: boolean;
    contain?: boolean;
    /** Width divided by height as the camera sees it. Small pictures are often squeezed. */
    ratio?: number;
    /** Otherwise only key frames are shown. */
    moving?: boolean;
    /** It is to be heard. */
    sound?: boolean;
    /** There is a picture on the screen. */
    shown?: boolean;
    status?: LiveState;
  }
  let {
    camera,
    full = false,
    contain = false,
    ratio,
    moving = true,
    sound = false,
    shown = $bindable(false),
    status = $bindable("loading"),
  }: Props = $props();
  let video = $state<HTMLVideoElement>();
  let live: Live | undefined;
  let onScreen = $state(false);
  let pageVisible = $state(!document.hidden);
  // The state of the cameras is renewed every few seconds. Without this step
  // each renewal would look like another camera and start the video again.
  const name = $derived(camera);

  // Only what somebody sees is requested from the cameras.
  $effect(() => {
    if (!video) return;
    const observer = new IntersectionObserver((entries) => {
      onScreen = entries.at(-1)?.isIntersecting ?? false;
    });
    observer.observe(video);
    return () => observer.disconnect();
  });
  $effect(() => {
    if (!video || !onScreen || !pageVisible) return;
    let failed = false;
    live = watch(video, name, full, untrack(() => !moving), sound, (state) => {
      // The next attempt is no news until it succeeds.
      if (state === "loading" && failed) return;
      failed = state === "unavailable";
      status = state;
    });
    return () => {
      live?.stop();
      live = undefined;
      shown = false;
    };
  });
  $effect(() => {
    // Read first, also while there is no video yet. Otherwise a later change would go unnoticed.
    const still = !moving;
    live?.setStill(still);
  });
  // A computer that loses many pictures gets fewer of them.
  $effect(() => {
    if (!video || !shown || !moving || previews.weak) return;
    const player = video;
    let before = player.getVideoPlaybackQuality();
    const timer = setInterval(() => {
      const now = player.getVideoPlaybackQuality();
      const dropped = now.droppedVideoFrames - before.droppedVideoFrames;
      const total = now.totalVideoFrames - before.totalVideoFrames;
      if (!document.hidden && isTooMuch(total - dropped, dropped)) previews.weak = true;
      before = now;
    }, 10_000);
    return () => clearInterval(timer);
  });
</script>

<svelte:document onvisibilitychange={() => (pageVisible = !document.hidden)} />

<div style:--ratio={ratio} class={{ known: ratio, contain }}>
  <video
    bind:this={video}
    class={{ shown }}
    muted={!sound}
    playsinline
    aria-hidden="true"
    onloadeddata={() => (shown = true)}
    onemptied={() => (shown = false)}
  ></video>
</div>

<style>
  div {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    overflow: hidden;
    container-type: size;
  }
  video {
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
  }
  .contain video {
    object-fit: contain;
  }
  /* The whole picture is stretched to its right shape, then cut or fitted. */
  .known video {
    object-fit: fill;
    width: max(100cqw, 100cqh * var(--ratio));
    height: max(100cqh, 100cqw / var(--ratio));
  }
  .known.contain video {
    width: min(100cqw, 100cqh * var(--ratio));
    height: min(100cqh, 100cqw / var(--ratio));
  }
  .shown {
    opacity: 1;
  }
</style>
