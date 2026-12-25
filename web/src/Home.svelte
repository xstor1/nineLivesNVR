<script lang="ts">
  import type { Overview } from "./api.ts";
  import { detectionTrouble } from "./events.ts";
  import Header from "./Header.svelte";
  import Latest from "./Latest.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import Picture from "./Picture.svelte";
  import Groups from "./Groups.svelte";
  import { numberKeys } from "./numbers.ts";
  import { history, inGroups, isOffline, present, summary, trouble, unusual, unusualTitle } from "./status.ts";
  import { groupLink } from "./groups.ts";
  import { clock, gridColumns } from "./time.ts";

  let { overview, groups, watches, onseen }: { overview: Overview; groups: string[]; watches: boolean; onseen: () => void } = $props();
  const cameras = $derived(inGroups(overview.cameras, groups));
  let width = $state(1200);
  const columns = $derived(gridColumns(cameras.length, width, 250, 16));
  const numbers = numberKeys(
    () => overview.cameras.length,
    (i) => (location.hash = `camera/${overview.cameras[i]?.name}`),
  );
  const now = $derived(time.now);
  const health = $derived(summary(overview));
  const blind = $derived(detectionTrouble(overview, now));
  const back = $derived(history(overview.cameras, now));
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (!(e.target instanceof HTMLElement && e.target.closest("input, select, dialog"))) numbers(e.key);
  }}
/>

<Header title={health.title} href={health.camera && `#camera/${health.camera.name}`}>
  {#snippet detail()}
    <span class="phone digits">Live, {clock(now)}.</span>
    {health.detail}
    <span class="desk">{back}</span>
  {/snippet}
  {#snippet actions()}
    <time class="desk digits"><span class="mute">Live</span> {clock(now)}</time>
    <a class="button icon" href={groupLink("wall", groups)} aria-label="Pictures only" title="Pictures only"><Icon name="full" /></a>
  {/snippet}
</Header>
{#if blind}<p class="card blind">{blind}</p>{/if}
{#if unusual(cameras)[0]}<a class="card blind" href="#camera/{unusual(cameras)[0]?.name}">{unusualTitle(cameras)}</a>{/if}

{#if overview.analyzer?.seen_ms}<Latest {overview} {onseen} />{/if}
<Groups cameras={overview.cameras} page="home" {groups} />
<div
  class={["grid", cameras.length < 5 && "few", cameras.length === 1 && "one"]}
  bind:clientWidth={width}
  style:--columns={columns}
>
  {#each cameras as camera (camera.name)}
    <a class={["card", present(camera) && "busy"]} href="#camera/{camera.name}">
      <span class="picture"><Picture {camera} count={cameras.length} /></span>
      <span class="name" title={camera.title}
        ><span>{camera.title}</span>{#if present(camera)}<span class="small now">{present(camera)}</span>{/if}</span
      >
      {#if !isOffline(camera) && trouble(camera, now)}<span class="name red">{trouble(camera, now)}</span>{/if}
    </a>
  {/each}
</div>
{#if !overview.cameras.length && !watches}
  <div class="none">
    <a class="button main" href="#setup/new">Add a camera</a>
    <a class="button" href="#setup/frigate">Import from Frigate</a>
  </div>
{/if}
<p class="phone mute end">{back}</p>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(var(--columns), minmax(0, 1fr));
    gap: 16px;
  }
  .few {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    width: min(100%, 1240px);
    margin: 0 auto;
  }
  .one {
    grid-template-columns: minmax(0, 1fr);
  }
  .blind {
    display: block;
    padding: 12px 16px;
  }
  a.card {
    min-width: 0;
    overflow: hidden;
  }
  a.card:hover {
    border-color: var(--edge);
  }
  .picture {
    display: block;
    aspect-ratio: 16 / 9;
  }
  /* Something is in front of the camera right now. */
  a.busy {
    border-color: var(--ink);
  }
  .name {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 14px 12px;
    font-weight: 500;
    line-height: 20px;
    white-space: nowrap;
  }
  .name > span {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .now {
    flex: none;
    max-width: 60%;
    line-height: 20px;
  }
  .name.red {
    padding-top: 0;
    margin-top: -6px;
  }
  time {
    margin-right: 8px;
    font-size: 20px;
    font-weight: 600;
  }
  time .mute {
    font-size: 15px;
    font-weight: 400;
  }
  .none {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 10px;
    padding: 72px 16px;
  }
  .end {
    text-align: center;
  }
  @media (min-width: 761px) {
    .phone {
      display: none;
    }
  }
  @media (max-width: 760px) {
    .desk,
    a.button.icon {
      display: none;
    }
    .grid:not(.one) {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 10px;
    }
    .grid :global(p) {
      font-size: 13px;
      line-height: 16px;
    }
    .name {
      padding: 7px 11px 8px;
      font-size: 13px;
    }
  }
</style>
