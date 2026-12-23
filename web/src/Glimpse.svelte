<script module lang="ts">
  import { getGlimpse } from "./api.ts";
  import { Glimpses } from "./glimpses.ts";

  const kept = new Glimpses((url) => URL.revokeObjectURL(url));

  /** Address of the picture of one moment, or nothing if it was not recorded. */
  export async function glimpse(camera: string, at: number): Promise<string | undefined> {
    const known = kept.find(camera, at);
    if (known) return known.url;
    const found = await getGlimpse(camera, at);
    if (!found) return undefined;
    const url = URL.createObjectURL(found.video);
    kept.add({ camera, covers: found.covers, url });
    return url;
  }
</script>

<script lang="ts">
  /** The picture of one moment, following it as fast as pictures come. */
  import { untrack } from "svelte";

  let { camera, at }: { camera: string; at: number } = $props();

  /** The next picture is prepared behind the one that is seen. */
  let videos = $state<HTMLVideoElement[]>([]);
  let front = $state(0);
  let shown = $state("");
  let busy = false;
  let gone = false;

  $effect(() => {
    void [camera, at];
    untrack(() => void follow());
  });
  $effect(() => () => void (gone = true));

  /** What was passed meanwhile is left out. */
  async function follow() {
    if (busy) return;
    busy = true;
    for (let done = ""; !gone && done !== `${camera} ${at}`; ) {
      done = `${camera} ${at}`;
      const url = await glimpse(camera, at).catch(() => undefined);
      // Without a picture the last one stays; the time beside it is right.
      if (url && url !== shown && !gone) await show(url);
    }
    busy = false;
  }

  function show(url: string): Promise<void> {
    const back = 1 - front;
    const video = videos[back];
    if (!video) return Promise.resolve();
    return new Promise((next) => {
      const end = (good: boolean) => {
        clearTimeout(timer);
        video.onloadeddata = video.onerror = null;
        if (good) [front, shown] = [back, url];
        next();
      };
      const timer = setTimeout(() => end(false), 3000);
      video.onloadeddata = () => end(true);
      video.onerror = () => end(false);
      video.src = url;
    });
  }
</script>

{#each [0, 1] as i (i)}
  <!-- Phones show the first picture only of a video that plays. -->
  <video bind:this={videos[i]} class={{ front: shown && i === front }} muted autoplay playsinline aria-hidden="true"></video>
{/each}

<style>
  video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    visibility: hidden;
  }
  .front {
    visibility: visible;
    background: #18181a;
  }
</style>
