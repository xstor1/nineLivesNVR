<script lang="ts">
  import Hls from "hls.js/light";
  import { untrack } from "svelte";
  import { playlistUrl } from "./api.ts";
  import { failure } from "./player.ts";
  import { covers, HOUR, positionOf, timeOf, type Piece } from "./time.ts";

  interface Props {
    camera: string;
    /** Where to play from. A new object moves the player even to the same time. */
    target: { ms: number };
    playing: boolean;
    speed: number;
    /** It is to be heard. */
    sound: boolean;
    ontime: (ms: number) => void;
    /** Everything known at the start of playback has been played. */
    onend: (ms: number) => void;
    /** There is no recording to start with. */
    onmissing: (ms: number) => void;
    /** The video has to be loaded before it can go on. */
    onstall?: (stalled: boolean) => void;
  }
  let { camera, target, playing = $bindable(), speed, sound, ontime, onend, onmissing, onstall }: Props = $props();

  /** One playlist covers this much; the next one follows by itself. */
  const LENGTH_MS = 2 * HOUR;

  let video = $state<HTMLVideoElement>();
  let hls: Hls | undefined;
  /** Ends what waits for a video that is loaded without hls.js. */
  let forget: (() => void) | undefined;
  let loaded = "";
  let pieces: Piece[] = [];
  let error = $state("");
  let loading = $state(true);
  let last = 0;
  /** Seconds between two pictures, measured while playing. */
  let frame = 0.04;

  /** The overview is loaded again every few seconds, and the same name of the camera must not move the video. */
  const name = $derived(camera);
  $effect(() => {
    const { ms } = target;
    const wanted = name;
    if (video) untrack(() => seek(wanted, ms));
  });
  $effect(() => () => {
    hls?.destroy();
    forget?.();
  });
  $effect(() => {
    if (video) video.playbackRate = speed;
    if (hls) hls.config.maxBufferLength = 20 * Math.max(speed, 1);
  });
  $effect(() => {
    if (!video) return;
    if (playing) start();
    else video.pause();
  });
  let paused = 0;
  /** The full screen of an iPhone was just left. */
  let left = -Infinity;
  // It has buttons of its own, and leaving it pauses the video twice, half a second apart.
  $effect(() => {
    const element = video;
    if (!element) return;
    const leave = () => {
      left = performance.now();
      playing = !(element.paused && left - paused > 100);
      if (playing) setTimeout(start);
    };
    element.addEventListener("webkitendfullscreen", leave);
    return () => element.removeEventListener("webkitendfullscreen", leave);
  });
  $effect(() => {
    const element = video;
    if (!element?.requestVideoFrameCallback) return;
    let id = 0;
    let before = 0;
    const measure = (_: number, { mediaTime }: { mediaTime: number }) => {
      const step = mediaTime - before;
      if (step > 0.005 && step < 0.21) frame = step;
      before = mediaTime;
      id = element.requestVideoFrameCallback(measure);
    };
    id = element.requestVideoFrameCallback(measure);
    return () => element.cancelVideoFrameCallback(id);
  });

  /**
   * Safari on iPhones can stand still for good, while it says that it plays, if it is asked to
   * before it has reached the place to start from. So whoever is too early is asked again then.
   */
  function start() {
    if (!video || (hls && (video.seeking || video.readyState < HTMLMediaElement.HAVE_FUTURE_DATA))) return;
    void video.play().catch(() => {});
  }
  const ready = () => {
    if (playing && video?.paused) start();
  };

  function seek(name: string, ms: number) {
    if (!video) return;
    last = ms;
    if (hls && name === loaded && covers(pieces, ms)) {
      video.currentTime = positionOf(pieces, ms);
      if (playing) start();
      return;
    }
    load(video, name, ms);
  }

  function load(element: HTMLVideoElement, name: string, ms: number) {
    hls?.destroy();
    hls = undefined;
    forget?.();
    forget = undefined;
    pieces = [];
    error = "";
    loading = true;
    onstall?.(true);
    loaded = name;
    const url = playlistUrl(name, ms, Math.min(ms + LENGTH_MS, Date.now() + 60_000));
    if (!Hls.isSupported()) {
      // Safari on iPhones plays the same playlist without help.
      const listening = new AbortController();
      const { signal } = listening;
      forget = () => listening.abort();
      element.addEventListener(
        "loadedmetadata",
        () => {
          const begin = startDate(element);
          if (begin) element.currentTime = Math.max((ms - begin) / 1000, 0);
          if (playing) start();
        },
        { once: true, signal },
      );
      element.addEventListener("error", () => void failed(url, ms, signal), { once: true, signal });
      element.src = url;
      return;
    }
    const player = new Hls({
      enableWorker: false,
      autoStartLoad: false,
      maxBufferLength: 20 * Math.max(speed, 1),
      backBufferLength: 60,
    });
    hls = player;
    player.on(Hls.Events.LEVEL_LOADED, (_, data) => {
      pieces = data.details.fragments;
      player.startLoad(positionOf(pieces, ms));
      element.playbackRate = speed;
    });
    let recovered = false;
    player.on(Hls.Events.ERROR, (_, data) => {
      if (!data.fatal) return;
      if (data.response?.code === 404) {
        give(404, ms);
      } else if (data.details === Hls.ErrorDetails.BUFFER_ADD_CODEC_ERROR) {
        error = "This browser cannot play the video format of this camera. Try another one, such as Safari or Edge.";
      } else if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !recovered) {
        recovered = true;
        player.recoverMediaError();
        return;
      } else {
        give(data.response?.code, ms);
      }
      loading = false;
      onstall?.(false);
      player.destroy();
      hls = undefined;
    });
    player.loadSource(url);
    player.attachMedia(element);
  }

  function give(status: number | undefined, ms: number) {
    const { text, missing } = failure(status);
    error = text;
    if (missing) onmissing(ms);
  }
  /** The video alone does not tell what was wrong, so the server is asked once more. */
  async function failed(url: string, ms: number, signal: AbortSignal) {
    const answer = await fetch(url, { signal }).catch(() => undefined);
    if (signal.aborted) return;
    loading = false;
    onstall?.(false);
    give(answer?.status, ms);
  }

  function startDate(element: HTMLVideoElement): number | undefined {
    const date = (element as unknown as { getStartDate?: () => Date }).getStartDate?.().getTime();
    return date === undefined || Number.isNaN(date) ? undefined : date;
  }

  function tick() {
    if (!video || video.seeking) return;
    const begin = startDate(video);
    const now = timeOf(pieces, video.currentTime) ?? (begin && begin + video.currentTime * 1000);
    if (now === undefined) return;
    last = now;
    ontime(now);
  }

  /** Shows the next or the previous picture. */
  export function step(direction: 1 | -1) {
    if (!video) return;
    playing = false;
    video.pause();
    video.currentTime += direction * frame;
  }
</script>

<!-- svelte-ignore a11y_media_has_caption -->
<video
  bind:this={video}
  muted={!sound}
  playsinline
  ontimeupdate={tick}
  onwaiting={() => onstall?.(true)}
  onplaying={() => onstall?.(false)}
  onseeked={() => {
    if (video && video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA) onstall?.(false);
    ready();
    tick();
  }}
  oncanplay={() => {
    onstall?.(false);
    ready();
  }}
  onpause={() => {
    paused = performance.now();
    if (playing && paused - left < 1500) setTimeout(start);
  }}
  onloadeddata={() => (loading = false)}
  onended={() => onend(last)}
></video>
{#if error}<p role="alert">{error}</p>{:else if loading}<p class="wait">Loading the recording…</p>{/if}

<style>
  video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  p {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    padding: 24px;
    color: #f2f2f3;
    text-align: center;
  }
  .wait {
    animation: appear 0s 0.6s both;
  }
  @keyframes appear {
    from {
      visibility: hidden;
    }
  }
</style>
