<script lang="ts">
  import { watch, type LiveState } from "./live.ts";

  interface Props {
    camera: string;
    /** The full picture instead of the small one. */
    full?: boolean;
    contain?: boolean;
    /** There is a picture on the screen. */
    shown?: boolean;
    status?: LiveState;
  }
  let {
    camera,
    full = false,
    contain = false,
    shown = $bindable(false),
    status = $bindable("loading"),
  }: Props = $props();
  let video = $state<HTMLVideoElement>();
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
    const stop = watch(video, name, full, (state) => {
      // The next attempt is no news until it succeeds.
      if (state === "loading" && failed) return;
      failed = state === "unavailable";
      status = state;
    });
    return () => {
      stop();
      shown = false;
    };
  });
</script>

<svelte:document onvisibilitychange={() => (pageVisible = !document.hidden)} />

<video
  bind:this={video}
  class={{ contain, shown }}
  muted
  playsinline
  aria-hidden="true"
  onloadeddata={() => (shown = true)}
  onemptied={() => (shown = false)}
></video>

<style>
  video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
  }
  .contain {
    object-fit: contain;
  }
  .shown {
    opacity: 1;
  }
</style>
