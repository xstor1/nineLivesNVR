<script lang="ts">
  import type { Overview } from "./api.ts";
  import { detectionTrouble } from "./events.ts";
  import Cat from "./Cat.svelte";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import Picture from "./Picture.svelte";
  import { history, summary, trouble } from "./status.ts";
  import { clock } from "./time.ts";

  let { overview, onlogout }: { overview: Overview; onlogout?: () => void } = $props();
  const now = $derived(time.now);
  const health = $derived(summary(overview));
  const blind = $derived(detectionTrouble(overview, now));
  const back = $derived(history(overview.cameras, now));
</script>

<Header title={health.title} href={health.camera && `#camera/${health.camera.name}`} {onlogout}>
  {#snippet lead()}<Cat size={44} />{/snippet}
  {#snippet detail()}
    <span class="phone digits">Live, {clock(now)}.</span>
    {health.detail}
    <span class="desk">{back}</span>
  {/snippet}
  {#snippet actions()}
    <time class="desk digits"><span class="mute">Live</span> {clock(now)}</time>
    {#if overview.analyzer?.seen_ms}<a class="button events" href="#events">Events</a>{/if}
    <a class="button icon" href="#wall" aria-label="Pictures only" title="Pictures only"><Icon name="full" /></a>
  {/snippet}
</Header>
{#if blind}<p class="card blind">{blind}</p>{/if}

<div class={["grid", overview.cameras.length < 5 && "few", overview.cameras.length === 1 && "one"]}>
  {#each overview.cameras as camera (camera.name)}
    <a class="card" href="#camera/{camera.name}">
      <span class="picture"><Picture {camera} count={overview.cameras.length} /></span>
      <span class="name" title={camera.title}>{camera.title}</span>
      {#if trouble(camera, now) === "Not being saved"}<span class="name red">Not being saved</span>{/if}
    </a>
  {/each}
</div>
<p class="phone mute end">{back}</p>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(300px, 100%), 1fr));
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
  .name {
    display: block;
    padding: 11px 14px 12px;
    overflow: hidden;
    font-weight: 500;
    line-height: 20px;
    text-overflow: ellipsis;
    white-space: nowrap;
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
