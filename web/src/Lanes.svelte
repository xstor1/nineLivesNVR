<script lang="ts">
  /** One row for each camera below the time bar: what was recorded, and when it saw something. */
  import { markTitle } from "./events.ts";
  import type { Mark } from "./api.ts";
  import { clock, type Range } from "./time.ts";

  interface Lane {
    camera: string;
    title: string;
    ranges: Range[];
    /** Recorded, but with something missing in the picture. */
    damaged: Range[];
    marks: Mark[];
  }
  interface Props {
    lanes: Lane[];
    /** What the time bar shows. */
    range: Range;
    at: number;
    /** The camera whose picture is large. */
    large?: string;
    onpick: (camera: string, ms: number) => void;
  }
  let { lanes, range, at, large, onpick }: Props = $props();

  const place = (ms: number) => ((Math.min(Math.max(ms, range[0]), range[1]) - range[0]) / (range[1] - range[0])) * 100;
  const seen = ([a, b]: Range) => b > range[0] && a < range[1];
  function pick(event: MouseEvent & { currentTarget: HTMLElement }, camera: string) {
    // From the keyboard there is no place.
    if (event.detail === 0) return onpick(camera, at);
    const box = event.currentTarget.getBoundingClientRect();
    onpick(camera, range[0] + ((event.clientX - box.left) / box.width) * (range[1] - range[0]));
  }
</script>

<div class="lanes">
  {#each lanes as lane (lane.camera)}
    <button type="button" aria-label="{lane.title}, {lane.marks.length} events" onclick={(e) => pick(e, lane.camera)}>
      {#each lane.ranges.filter(seen) as [a, b] (a)}
        <i style:left="{place(a)}%" style:width="{place(b) - place(a)}%"></i>
      {/each}
      {#each lane.damaged.filter(seen) as [a, b] (a)}
        <i class="broken" style:left="{place(a)}%" style:width="{place(b) - place(a)}%" title="Video damaged, {clock(a)}"></i>
      {/each}
      {#each lane.marks.filter((m) => seen([m.from_ms, m.to_ms])) as m (m.from_ms)}
        <b style:left="{place(m.from_ms)}%" style:width="{place(m.to_ms) - place(m.from_ms)}%" title="{markTitle(m)}, {clock(m.from_ms)}"></b>
      {/each}
      <span class={["small", { large: lane.camera === large }]}>{lane.title}</span>
    </button>
  {/each}
  {#if at >= range[0] && at <= range[1]}<em style:left="{place(at)}%"></em>{/if}
</div>

<style>
  .lanes {
    position: relative;
    display: grid;
    gap: 2px;
    max-height: 240px;
    overflow-x: hidden;
    overflow-y: auto;
  }
  button {
    position: relative;
    height: 24px;
    padding: 0;
    overflow: hidden;
    border: 0;
    border-radius: 6px;
    background: var(--fill);
    color: inherit;
    text-align: left;
    cursor: pointer;
  }
  button:hover {
    box-shadow: inset 0 0 0 1px var(--edge);
  }
  i,
  b {
    position: absolute;
    bottom: 3px;
  }
  i {
    height: 2px;
    background: var(--rec);
  }
  /* Gaps in the line of what was recorded. */
  .broken {
    min-width: 4px;
    background: repeating-linear-gradient(90deg, var(--fill) 0 2px, transparent 2px 4px);
  }
  b {
    top: 5px;
    min-width: 4px;
    border-radius: 3px;
    background: var(--ink);
  }
  span {
    position: relative;
    z-index: 1;
    display: inline-block;
    max-width: 40%;
    overflow: hidden;
    padding: 0 8px;
    border-radius: 6px 0 0 6px;
    background: var(--fill);
    color: var(--mute);
    line-height: 24px;
    text-overflow: ellipsis;
    vertical-align: top;
    white-space: nowrap;
  }
  .large {
    color: var(--ink);
    font-weight: 500;
  }
  em {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--ink);
    box-shadow: 0 0 0 1px var(--card);
    pointer-events: none;
  }
</style>
