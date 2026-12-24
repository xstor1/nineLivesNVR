<script lang="ts">
  import type { Overview } from "./api.ts";
  import Cat from "./Cat.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import Picture from "./Picture.svelte";
  import Groups from "./Groups.svelte";
  import { numberKeys } from "./numbers.ts";
  import { inGroups, isOffline, present, summary, trouble } from "./status.ts";
  import { clock, wallColumns } from "./time.ts";
  import Zoomed from "./Zoomed.svelte";

  let { overview, groups }: { overview: Overview; groups: string[] } = $props();
  const cameras = $derived(inGroups(overview.cameras, groups));
  const numbers = numberKeys(
    () => overview.cameras.length,
    (i) => (location.hash = `camera/${overview.cameras[i]?.name}`),
  );
  const health = $derived(summary(overview));
  let [width, height] = $state([1600, 900]);
  const columns = $derived(wallColumns(cameras.length, width, height));
  const rows = $derived(Math.ceil(cameras.length / columns));
  let full = $state(document.fullscreenElement !== null);

  function toggle() {
    if (full) void document.exitFullscreen();
    else void document.documentElement.requestFullscreen?.().catch(() => {});
  }
  function leave() {
    if (document.fullscreenElement) void document.exitFullscreen();
    location.hash = "";
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target instanceof HTMLElement && e.target.closest("dialog, input")) return;
    if (e.key === "Escape") leave();
    if (e.key === "f") toggle();
    numbers(e.key);
  }}
/>
<svelte:document onfullscreenchange={() => (full = document.fullscreenElement !== null)} />

<main>
  <header>
    <button class="button icon" type="button" aria-label="Back to all cameras" title="Back to all cameras" onclick={leave}>
      <Icon name="back" />
    </button>
    <Cat size={28} asleep={!overview.recorder.running} />
    <p><b class={{ red: health.bad }}>{health.title}.</b> <span class="mute">{health.detail}</span></p>
    <Groups cameras={overview.cameras} page="wall" {groups} />
    <time class="digits">{clock(time.now)}</time>
    <button class="button icon" type="button" aria-label="Full screen" title="Full screen" onclick={toggle}>
      <Icon name={full ? "leave" : "full"} />
    </button>
  </header>
  <div
    class="wall"
    bind:clientWidth={width}
    bind:clientHeight={height}
    style:grid-template-columns="repeat({columns}, minmax(0, 1fr))"
    style:grid-template-rows="repeat({rows}, minmax(0, 1fr))"
  >
    {#each cameras as camera (camera.name)}
      <a class={{ busy: present(camera) }} href="#camera/{camera.name}">
        <Zoomed tile><Picture {camera} count={cameras.length} contain /></Zoomed>
        <span class="name">{camera.title}{present(camera) && `: ${present(camera).toLowerCase()}`}</span>
        {#if !isOffline(camera) && trouble(camera, time.now)}<span class="name bad">{trouble(camera, time.now)}</span>{/if}
      </a>
    {/each}
  </div>
</main>

<style>
  main {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    gap: 10px;
    min-height: 0;
    flex: 1;
    padding: 10px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  p {
    flex: 1;
    min-width: 0;
  }
  b {
    font-weight: 500;
  }
  time {
    font-size: 20px;
    font-weight: 600;
  }
  .wall {
    display: grid;
    gap: 6px;
    min-height: 0;
  }
  a {
    position: relative;
    display: block;
    min-height: 0;
    overflow: hidden;
    border-radius: 8px;
  }
  /* Something is in front of the camera right now. */
  .busy::after {
    content: "";
    position: absolute;
    inset: 0;
    border: 2px solid var(--ink);
    border-radius: 8px;
    pointer-events: none;
  }
  .name {
    position: absolute;
    bottom: 8px;
    left: 8px;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgb(17 17 19 / 0.78);
    color: #f2f2f3;
    font-size: 13px;
    font-weight: 500;
    line-height: 18px;
  }
  .bad {
    right: 8px;
    left: auto;
    color: #ff8a7a;
  }
</style>
