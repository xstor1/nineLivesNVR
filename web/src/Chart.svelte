<script lang="ts">
  /** One measured value over time. Pointing at it shows the value of that moment. */
  import type { Series } from "./api.ts";
  import { time } from "./now.svelte.ts";
  import { highest, lines } from "./system.ts";
  import { clock, moment } from "./time.ts";

  let {
    name,
    values,
    max,
    from,
    step,
    text,
    at = $bindable(),
  }: {
    name: string;
    values: Series;
    /** Value at the top. */
    max: number;
    from: number;
    step: number;
    text: (value: number | null) => string;
    /** Number of the part that is pointed at, shared by all charts. */
    at?: number;
  } = $props();

  const drawn = $derived(lines(values, max));
  const middle = $derived(at === undefined ? 0 : ((at + 0.5) / values.length) * 100);
  const value = $derived(at === undefined ? null : (values[at] ?? null));
  const when = $derived(at === undefined ? 0 : from + (at + 0.5) * step);

  function point(event: PointerEvent & { currentTarget: HTMLElement }) {
    const box = event.currentTarget.getBoundingClientRect();
    const place = Math.floor(((event.clientX - box.left) / box.width) * values.length);
    at = Math.min(values.length - 1, Math.max(0, place));
  }
</script>

<div
  class="chart"
  role="img"
  aria-label="{name} since {moment(from, time.now)}, at most {text(highest(values))}"
  onpointermove={point}
  onpointerdown={point}
  onpointerleave={() => (at = undefined)}
>
  {#if at === undefined}<span class="small mute scale">{text(max)}</span>{/if}
  <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
    <path class="grid" d="M0 0H100M0 50H100M0 100H100" />
    <path class="area" d={drawn.area} />
    <path class="line" d={drawn.line} />
  </svg>
  {#if at !== undefined}
    <span class="cross" style:left="{middle}%"></span>
    {#if value !== null}
      <span class="dot" style:left="{middle}%" style:top="{100 - Math.min(1, value / max) * 100}%"></span>
    {/if}
    <span class="small tip digits" style:left="{middle}%" style:translate="{-middle}%"
      >{clock(when)} &nbsp;<b>{text(value)}</b></span
    >
  {/if}
</div>

<style>
  .chart {
    position: relative;
    height: 96px;
    touch-action: pan-y;
  }
  svg {
    display: block;
    width: 100%;
    height: 100%;
    overflow: visible;
  }
  path {
    fill: none;
    vector-effect: non-scaling-stroke;
  }
  .grid {
    stroke: var(--line);
    stroke-width: 1;
  }
  .area {
    fill: var(--ink);
    opacity: 0.08;
  }
  .line {
    stroke: var(--ink);
    stroke-width: 2;
    stroke-linejoin: round;
  }
  .scale {
    position: absolute;
    top: 3px;
    right: 0;
    pointer-events: none;
  }
  .cross {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--edge);
    pointer-events: none;
  }
  .dot {
    position: absolute;
    width: 12px;
    height: 12px;
    margin: -6px 0 0 -5.5px;
    border: 2px solid var(--card);
    border-radius: 6px;
    background: var(--ink);
    pointer-events: none;
  }
  .tip {
    position: absolute;
    top: 4px;
    z-index: 1;
    padding: 4px 8px;
    border-radius: 8px;
    background: var(--ink);
    color: var(--on);
    white-space: nowrap;
    pointer-events: none;
  }
  b {
    font-weight: 600;
  }
</style>
