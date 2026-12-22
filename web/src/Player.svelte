<script lang="ts">
  import Hls from "hls.js/light";
  import { playlistUrl } from "./api.ts";
  import { t } from "./text.ts";
  import { positionOf, timeOf, type Piece } from "./time.ts";

  interface Props {
    camera: string;
    start: number;
    ontime: (ms: number) => void;
    onseek: (ms: number) => void;
  }
  let { camera, start, ontime, onseek }: Props = $props();

  /** One playlist covers this much; the next one follows by itself. */
  const LENGTH_MS = 2 * 3_600_000;

  let video = $state<HTMLVideoElement>();
  let pieces: Piece[] = [];
  let error = $state("");
  let shown = $state<number>();
  let paused = $state(true);
  let speed = $state(1);

  $effect(() => {
    if (!video) return;
    const element = video;
    const from = start;
    const url = playlistUrl(camera, from, Math.min(from + LENGTH_MS, Date.now()));
    pieces = [];
    error = "";
    element.playbackRate = speed;
    const begin = () => void element.play().catch(() => {});

    if (!Hls.isSupported()) {
      // Safari on older iPhones plays the same playlist without help.
      element.src = url;
      element.addEventListener("loadedmetadata", begin, { once: true });
      return () => element.removeAttribute("src");
    }
    const hls = new Hls({
      enableWorker: false,
      autoStartLoad: false,
      maxBufferLength: 20,
      backBufferLength: 30,
    });
    hls.on(Hls.Events.LEVEL_LOADED, (_, data) => {
      pieces = data.details.fragments;
      hls.startLoad(positionOf(pieces, from));
      begin();
    });
    let recovered = false;
    hls.on(Hls.Events.ERROR, (_, data) => {
      if (!data.fatal) return;
      if (data.response?.code === 404) {
        error = t.noVideo;
      } else if (data.details === Hls.ErrorDetails.BUFFER_ADD_CODEC_ERROR) {
        error = t.codecUnsupported;
      } else if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !recovered) {
        recovered = true;
        hls.recoverMediaError();
        return;
      } else {
        error = t.playFailed;
      }
      hls.destroy();
    });
    hls.loadSource(url);
    hls.attachMedia(element);
    return () => hls.destroy();
  });

  $effect(() => {
    if (video) video.playbackRate = speed;
  });

  function tick() {
    if (!video) return;
    const native = (video as unknown as { getStartDate?: () => Date }).getStartDate?.().getTime();
    const now = timeOf(pieces, video.currentTime) ?? (native ? native + video.currentTime * 1000 : undefined);
    if (now === undefined || Number.isNaN(now)) return;
    shown = now;
    ontime(now);
  }

  function step(seconds: number) {
    if (shown !== undefined) onseek(shown + seconds * 1000);
  }

  function toggle() {
    if (video?.paused) void video.play().catch(() => {});
    else video?.pause();
  }
</script>

<section>
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    bind:this={video}
    bind:paused
    muted
    playsinline
    ontimeupdate={tick}
    onended={() => step(1)}
  ></video>
  {#if error}<p role="alert">{error}</p>{/if}
  <div class="controls">
    <button onclick={() => step(-10)} aria-label={t.back}>−10 s</button>
    <button onclick={toggle}>{paused ? t.play : t.pause}</button>
    <button onclick={() => step(10)} aria-label={t.forward}>+10 s</button>
    <label>
      {t.speed}
      <select bind:value={speed}>
        {#each [0.5, 1, 2, 4, 8] as s (s)}<option value={s}>{s}×</option>{/each}
      </select>
    </label>
    <time>{shown === undefined ? "" : new Date(shown).toLocaleString()}</time>
  </div>
</section>

<style>
  section {
    position: relative;
    max-width: 80rem;
    margin: 0.5rem auto 0;
  }
  video {
    display: block;
    width: 100%;
    max-height: 70vh;
    aspect-ratio: 16 / 9;
    background: #000;
    border-radius: 6px;
  }
  p {
    position: absolute;
    top: 30%;
    width: 100%;
    margin: 0;
    text-align: center;
    color: #cfd6dd;
    font-weight: 600;
  }
  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    padding: 0.6rem 0;
  }
  time {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }
</style>
