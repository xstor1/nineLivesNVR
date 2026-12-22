<script lang="ts">
  import type { Camera } from "./api.ts";
  import { watch, type LiveState } from "./live.ts";
  import { t } from "./text.ts";

  let { camera }: { camera: Camera } = $props();
  let video = $state<HTMLVideoElement>();
  let live = $state<LiveState>("loading");
  let onScreen = $state(false);
  let pageVisible = $state(!document.hidden);
  const name = $derived(camera.name);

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
    return watch(video, name, (state) => (live = state));
  });
</script>

<svelte:document onvisibilitychange={() => (pageVisible = !document.hidden)} />

<article>
  <a href="#recordings/{camera.name}" aria-label="{t.watch} {camera.title}">
    <video bind:this={video} muted playsinline autoplay></video>
    {#if live === "unavailable"}
      <span class="note">{t.liveUnavailable}</span>
    {:else if live === "unsupported"}
      <span class="note">{t.codecUnsupported}</span>
    {/if}
  </a>
  <footer>
    <strong>{camera.title}</strong>
    <span class={camera.state}>{t[camera.state]}</span>
    {#if camera.error}<small>{camera.error}</small>{/if}
  </footer>
</article>

<style>
  article {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    overflow: hidden;
  }
  a {
    display: block;
    position: relative;
    aspect-ratio: 16 / 9;
    background: #000;
  }
  a:focus-visible {
    outline-offset: -3px;
  }
  video {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .note {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    padding: 1rem;
    text-align: center;
    color: #cfd6dd;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0 0.75rem;
    padding: 0.5rem 0.75rem;
  }
  footer span::before {
    content: "";
    display: inline-block;
    width: 0.6em;
    height: 0.6em;
    margin-right: 0.4em;
    border-radius: 50%;
    background: currentColor;
  }
  .recording {
    color: var(--good);
  }
  .connecting {
    color: var(--quiet);
  }
  .waiting {
    color: var(--bad);
  }
  small {
    flex-basis: 100%;
    color: var(--quiet);
  }
</style>
