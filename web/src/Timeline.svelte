<script lang="ts">
  import type { Range } from "./time.ts";

  interface Props {
    from: number;
    to: number;
    ranges: Range[];
    current?: number;
    label: string;
    /** Distance of the lines, and how many of them share one time label. */
    tick: number;
    labelEvery: number;
    onpick: (ms: number) => void;
  }
  let { from, to, ranges, current, label, tick, labelEvery, onpick }: Props = $props();

  let hover = $state<number>();
  const percent = (ms: number) => ((Math.min(Math.max(ms, from), to) - from) / (to - from)) * 100;
  const clock = (ms: number, seconds = true) =>
    new Date(ms).toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
      second: seconds ? "2-digit" : undefined,
    });
  // In real time, so that labels are right on days with a clock change.
  const ticks = $derived(Array.from({ length: Math.round((to - from) / tick) }, (_, i) => from + i * tick));
  const visible = $derived(ranges.filter(([a, b]) => b > from && a < to));
  const shown = $derived(current !== undefined && current >= from && current <= to);

  function timeAt(event: MouseEvent & { currentTarget: HTMLElement }) {
    const box = event.currentTarget.getBoundingClientRect();
    return from + ((event.clientX - box.left) / box.width) * (to - from);
  }
  function key(event: KeyboardEvent) {
    const steps: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, PageUp: 5, PageDown: -5 };
    const step = steps[event.key];
    if (step === undefined) return;
    event.preventDefault();
    onpick(Math.min(Math.max((shown && current ? current : from) + (step * tick) / 5, from), to - 1));
  }
</script>

<div
  class="timeline"
  role="slider"
  tabindex="0"
  aria-label={label}
  aria-valuemin={from}
  aria-valuemax={to}
  aria-valuenow={shown ? current : from}
  aria-valuetext={shown && current ? clock(current) : ""}
  onclick={(e) => onpick(timeAt(e))}
  onkeydown={key}
  onmousemove={(e) => (hover = timeAt(e))}
  onmouseleave={() => (hover = undefined)}
>
  <svg viewBox="0 0 100 10" preserveAspectRatio="none" aria-hidden="true">
    {#each visible as [a, b] (a)}
      <rect x={percent(a)} width={Math.max(percent(b) - percent(a), 0.05)} y="0" height="10" />
    {/each}
    {#each ticks as h (h)}
      <line x1={percent(h)} x2={percent(h)} y1="0" y2="10" vector-effect="non-scaling-stroke" />
    {/each}
    {#if shown && current}
      <line
        class="now"
        x1={percent(current)}
        x2={percent(current)}
        y1="0"
        y2="10"
        vector-effect="non-scaling-stroke"
      />
    {/if}
  </svg>
</div>
<div class="scale" aria-hidden="true">
  {#each ticks.filter((_, i) => i % labelEvery === 0) as h (h)}<span>{clock(h, false)}</span>{/each}
</div>
<p>{hover === undefined ? "" : clock(hover)}</p>

<style>
  .timeline {
    height: 2.5rem;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 6px;
    overflow: hidden;
    cursor: pointer;
  }
  svg {
    display: block;
    width: 100%;
    height: 100%;
  }
  rect {
    fill: var(--accent);
    opacity: 0.75;
  }
  line {
    stroke: var(--line);
    stroke-width: 1;
  }
  .now {
    stroke: var(--bad);
    stroke-width: 3;
  }
  .scale {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: 1fr;
    font-size: 0.8rem;
    color: var(--quiet);
    font-variant-numeric: tabular-nums;
  }
  p {
    margin: 0;
    min-height: 1.5em;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
</style>
