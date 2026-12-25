<script lang="ts">
  /** The picture of an event. Under the pointer it shows what happened. */
  import { type Found, previewUrl, thumbnailUrl } from "./api.ts";
  import { glance } from "./events.ts";
  import { previews } from "./previews.svelte.ts";

  interface Props {
    event: Found;
    /** There is a recording of it. */
    recorded: boolean;
    now: number;
  }
  let { event, recorded, now }: Props = $props();

  /** Whoever only passes with the pointer wants nothing. */
  const REST = 350;
  let wanted = $state(false);
  let shown = $state(false);
  let failed = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => () => clearTimeout(timer));

  function enter(e: PointerEvent) {
    // A finger that scrolls the list touches everything.
    if (e.pointerType !== "mouse" || !recorded || failed || previews.choice === "still") return;
    timer = setTimeout(() => (wanted = true), REST);
  }
  function leave() {
    clearTimeout(timer);
    wanted = shown = false;
  }
  /** Without this the browser would load the rest of a video that nobody sees. */
  const letGo = (video: HTMLVideoElement) => {
    // Fast enough to tell what happened, slow enough to see it.
    video.playbackRate = 1.5;
    return () => {
      video.removeAttribute("src");
      video.load();
    };
  };
  const part = $derived(glance(event, now));
  const place = $derived(event.area ? `${(event.area.x + event.area.w / 2) * 100}% ${(event.area.y + event.area.h / 2) * 100}%` : undefined);
</script>

<span class="picture" role="presentation" onpointerenter={enter} onpointerleave={leave}>
  <img src={thumbnailUrl(event)} alt="" loading="lazy" onerror={(i) => ((i.currentTarget as HTMLElement).style.visibility = "hidden")} />
  {#if wanted}
    <!-- svelte-ignore a11y_media_has_caption -->
    <video
      class={{ shown }}
      style:object-position={place}
      src={previewUrl(event.camera, ...part)}
      muted
      autoplay
      loop
      playsinline
      disablepictureinpicture
      aria-hidden="true"
      onplaying={() => (shown = true)}
      onerror={() => {
        // Without the video the picture stays, which is no failure worth a word.
        failed = true;
        leave();
      }}
      {@attach letGo}
    ></video>
  {/if}
</span>

<style>
  .picture {
    position: relative;
    display: block;
    aspect-ratio: 4 / 3;
    overflow: hidden;
    background: var(--fill);
  }
  img,
  video {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  video {
    position: absolute;
    inset: 0;
    opacity: 0;
    transition: opacity 0.15s;
    pointer-events: none;
  }
  .shown {
    opacity: 1;
  }
</style>
