<script lang="ts">
  import Glimpse from "./Glimpse.svelte";
  import { drag, type Grip, lasts, snap } from "./save.ts";
  import {
    clock,
    DAY,
    dayName,
    gaps,
    MINUTE,
    type Range,
    recordedAt,
    SECOND,
    startOfDay,
    ticks,
    view,
  } from "./time.ts";

  interface Props {
    camera: string;
    /** Width of the picture for its height. */
    ratio?: number;
    /** The moment on the screen. */
    at: number;
    now: number;
    /** Length of the bar. */
    span: number;
    /** Live video is on the screen. */
    live?: boolean;
    ranges: Range[];
    /** Recorded, but with something missing in the picture. */
    damaged?: Range[];
    /** The ranges are known, so what is missing was not recorded. */
    known: boolean;
    /** The moment under the finger while the bar is being moved. */
    preview?: number;
    /** Events, shown under the recordings. */
    marks?: { from: number; to: number; title: string }[];
    /** Moments that somebody has marked, shown above the recordings. */
    flags?: { from: number; to: number; title: string }[];
    /** A part that is being chosen. Its ends can be dragged. */
    chosen?: Range;
    /** The middle of the bar while a part is chosen; it does not follow the playback then. */
    centre?: number;
    /** The moment under the finger while the part is being changed. */
    trimming?: number;
    ontrim?: (grip: Grip) => void;
    onpick: (ms: number) => void;
  }
  let { camera, ratio = 16 / 9, at, now, span = $bindable(), live = false, ranges, damaged = [], known, preview = $bindable(), marks = [], flags = [], chosen = $bindable(), centre = $bindable(), trimming = $bindable(), ontrim, onpick }: Props = $props();

  const SHORTEST = 2 * MINUTE;
  /** Width of the small picture above the bar. */
  const BOX = 256;
  let width = $state(1000);
  let hover = $state<number>();
  const pointers = new Map<number, number>();
  let grip: { x: number; at: number; moved: boolean } | undefined;
  let pinch: { distance: number; span: number } | undefined;

  const day = $derived(span >= DAY);
  const shown = $derived(preview ?? at);
  /** The bar stands still and the moment moves on it, instead of the other way round. */
  const still = $derived(day || centre !== undefined);
  const range = $derived(live && day ? view(now, span, true) : view(day ? shown : (centre ?? shown), span));
  const place = (ms: number) => ((ms - range[0]) / (range[1] - range[0])) * 100;
  const pixels = ([a, b]: Range) => ((place(b) - place(a)) / 100) * width;
  const cut = ([a, b]: Range): Range => [Math.max(a, range[0]), Math.min(b, range[1])];
  const visible = $derived(ranges.filter(([a, b]) => b > range[0] && a < range[1]).map(cut));
  const broken = $derived(damaged.filter(([a, b]) => b > range[0] && a < range[1]).map(cut));
  const missing = $derived(known ? gaps(ranges, [range[0], Math.min(range[1], now)]) : []);
  const marked = $derived(marks.filter((m) => m.to > range[0] && m.from < range[1]));
  const flagged = $derived(flags.filter((f) => f.to >= range[0] && f.from < range[1]));
  /** What the mouse points at. */
  const pointed = $derived.by(() => {
    if (hover === undefined) return "";
    const near = (range[1] - range[0]) / 250;
    const at = hover;
    const under = [...flagged, ...marked].filter((m) => at > m.from - near && at < m.to + near);
    return [...new Set(under.map((m) => m.title))].slice(0, 2).join(", ");
  });
  const labels = $derived(
    ticks(range, width).filter((t) => (place(t) / 100) * width > 20 && ((100 - place(t)) / 100) * width > 20),
  );

  const timeAt = (x: number, box: DOMRect) => range[0] + ((x - box.left) / box.width) * (range[1] - range[0]);
  const zoom = (factor: number, from = span) => {
    const wanted = from * factor;
    // The whole day stands still, so it is a step of its own.
    span = wanted > 16 * 60 * MINUTE ? DAY : Math.max(wanted, SHORTEST);
  };
  const distance = () => {
    const [a = 0, b = 0] = pointers.values();
    return Math.max(Math.abs(a - b), 20);
  };

  type Pointer = PointerEvent & { currentTarget: HTMLElement };

  /** What is held of the chosen part, and how far from its time the finger is. */
  let held = $state<Grip>();
  let offset = 0;
  let finger = 0;
  /** Ends stick to these: what was seen, and where recordings begin and end. */
  const edges = $derived([...[...marked, ...flagged].flatMap((m) => [m.from, m.to]), ...visible.flat()].filter((t) => t > range[0] && t < range[1]));
  let bar = $state<HTMLElement>();

  function grab(event: Pointer, grip: Grip) {
    if (event.button !== 0 || !chosen || !bar || held) return;
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    held = grip;
    hover = undefined;
    finger = event.clientX;
    offset = timeAt(finger, bar.getBoundingClientRect()) - (grip === "end" ? chosen[1] : chosen[0]);
    trimming = grip === "end" ? chosen[1] : chosen[0];
  }
  function pull(event: Pointer) {
    if (!held) return;
    event.stopPropagation();
    if (event.clientX === finger) return;
    finger = event.clientX;
    trim(event.altKey);
  }
  function trim(exact = false) {
    if (!held || !chosen || !bar) return;
    const wanted = timeAt(finger, bar.getBoundingClientRect()) - offset;
    const near = ((range[1] - range[0]) / width) * 7;
    chosen = drag(chosen, held, exact ? wanted : snap(wanted, edges, near), now);
    trimming = held === "end" ? chosen[1] : chosen[0];
  }
  function drop(event: Pointer) {
    if (!held) return;
    event.stopPropagation();
    const grip = held;
    held = undefined;
    trimming = undefined;
    ontrim?.(grip);
  }
  /** At the edge the bar moves on, so a part can become longer than what is seen. */
  $effect(() => {
    if (!held || day) return;
    const timer = setInterval(() => {
      const box = bar?.getBoundingClientRect();
      if (!box || centre === undefined) return;
      const [left, right] = [finger - box.left, box.right - finger];
      const by = left < 28 ? Math.max(left, 0) - 28 : right < 28 ? 28 - Math.max(right, 0) : 0;
      if (!by) return;
      centre = Math.min(centre + by * (span / box.width) * 0.18, now);
      trim(true);
    }, 33);
    return () => clearInterval(timer);
  });
  function nudge(event: KeyboardEvent, grip: Grip) {
    const step = { ArrowLeft: -SECOND, ArrowRight: SECOND }[event.key];
    if (!step || !chosen) return;
    event.preventDefault();
    event.stopPropagation();
    chosen = drag(chosen, grip, (grip === "end" ? chosen[1] : chosen[0]) + step * (event.shiftKey ? 10 : 1), now);
    ontrim?.(grip);
  }

  function down(event: Pointer) {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    pointers.set(event.pointerId, event.clientX);
    if (pointers.size === 2) {
      pinch = { distance: distance(), span };
      grip = undefined;
      preview = undefined;
    } else if (pointers.size === 1) {
      grip = { x: event.clientX, at: shown, moved: false };
    }
  }
  function move(event: Pointer) {
    const box = event.currentTarget.getBoundingClientRect();
    hover = event.pointerType === "mouse" ? timeAt(event.clientX, box) : undefined;
    if (!pointers.has(event.pointerId)) return;
    pointers.set(event.pointerId, event.clientX);
    if (held) return;
    if (pinch) return zoom(pinch.distance / distance(), pinch.span);
    if (!grip) return;
    if (Math.abs(event.clientX - grip.x) > 4) grip.moved = true;
    if (!grip.moved) return;
    hover = undefined;
    const wanted = still
      ? Math.min(Math.max(timeAt(event.clientX, box), range[0]), range[1] - 1)
      : grip.at - ((event.clientX - grip.x) / box.width) * span;
    preview = Math.min(wanted, now);
  }
  function up(event: Pointer) {
    const was = grip;
    release(event, true);
    if (!was) return;
    const target = was.moved ? preview : timeAt(event.clientX, event.currentTarget.getBoundingClientRect());
    preview = undefined;
    if (target !== undefined) onpick(Math.min(target, now));
  }
  function release(event: PointerEvent, keep = false) {
    pointers.delete(event.pointerId);
    grip = undefined;
    if (pointers.size < 2) pinch = undefined;
    if (!keep) preview = undefined;
  }
  function wheel(event: WheelEvent) {
    event.preventDefault();
    if (event.deltaY) zoom(event.deltaY > 0 ? 1.2 : 1 / 1.2, day && event.deltaY < 0 ? 16 * 60 * MINUTE : span);
  }
  function key(event: KeyboardEvent) {
    const step = { PageUp: 10 * MINUTE, PageDown: -10 * MINUTE }[event.key];
    if (!step) return;
    event.preventDefault();
    onpick(Math.min(shown + step, now));
  }
</script>

<div
  class="bar digits"
  role="slider"
  tabindex="0"
  aria-label="Time of the recording"
  aria-valuemin={range[0]}
  aria-valuemax={range[1]}
  aria-valuenow={shown}
  aria-valuetext="{dayName(shown, now)}, {clock(shown)}"
  bind:this={bar}
  bind:clientWidth={width}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={release}
  onpointerleave={() => (hover = undefined)}
  onwheel={wheel}
  onkeydown={key}
>
  <div class="window">
    {#each labels as t (t)}
      <span class="label" style:left="{place(t)}%">
        {t === startOfDay(t) && (!day || live) ? dayName(t, now) : clock(t, false)}
      </span>
    {/each}
    {#each missing as gap (gap[0])}
      <span class="gap" style:left="{place(gap[0])}%" style:width="{place(gap[1]) - place(gap[0])}%">
        {#if pixels(gap) > 110}<span>Not recorded</span>{/if}
      </span>
    {/each}
    {#each visible as part (part[0])}
      <span class="recorded" style:left="{place(part[0])}%" style:width="{place(part[1]) - place(part[0])}%"></span>
    {/each}
    {#each broken as part (part[0])}
      <span class="broken" style:left="{place(part[0])}%" style:width="{place(part[1]) - place(part[0])}%"></span>
    {/each}
    {#if chosen && chosen[1] > range[0] && chosen[0] < range[1]}
      <span class="outside" style:left="0" style:width="{place(chosen[0])}%"></span>
      <span class="outside" style:left="{place(chosen[1])}%" style:right="0"></span>
      <span class="chosen" style:left="{place(chosen[0])}%" style:width="{place(chosen[1]) - place(chosen[0])}%"></span>
    {/if}
    {#each marked as m, i (i)}
      <span class="mark" style:left="{place(m.from)}%" style:width="{place(Math.min(m.to, range[1])) - place(m.from)}%"></span>
    {/each}
    {#each flagged as f, i (i)}
      <span class="flag" style:left="{place(f.from)}%" style:width="{place(Math.min(f.to, range[1])) - place(f.from)}%"
        ><svg width="10" height="13" viewBox="0 0 10 13" aria-hidden="true"><path d="M0 0h10v13l-5-4-5 4z" /></svg></span
      >
    {/each}
    {#if shown < now - 5000 && now < range[1]}
      <span class="now" style:left="{place(now)}%">Now</span>
    {/if}
  </div>
  {#if shown >= range[0] && shown <= range[1]}
    <svg class="slit" width="14" height="56" viewBox="0 0 14 56" aria-hidden="true" style:left="{place(shown)}%">
      <path d="M7 2 C13 18 13 38 7 54 C1 38 1 18 7 2 Z" />
    </svg>
  {/if}
  {#if chosen}
    {#each [["start", chosen[0], "Start of the part"], ["end", chosen[1], "End of the part"]] as const as [grip, ms, title] (grip)}
      {#if ms >= range[0] && ms <= range[1]}
        <div
          class={["handle", grip, { held: held === grip }]}
          style:left="{place(ms)}%"
          role="slider"
          tabindex="0"
          aria-label={title}
          aria-valuemin={range[0]}
          aria-valuemax={range[1]}
          aria-valuenow={ms}
          aria-valuetext={clock(ms)}
          onpointerdown={(e) => grab(e, grip)}
          onpointermove={pull}
          onpointerup={drop}
          onpointercancel={drop}
          onkeydown={(e) => nudge(e, grip)}
        >
          <i></i>
          {#if held === grip}<span class="time">{clock(ms)}</span>{/if}
        </div>
      {/if}
    {/each}
    {const middle = $derived((Math.max(chosen[0], range[0]) + Math.min(chosen[1], range[1])) / 2)}
    {#if chosen[1] > range[0] && chosen[0] < range[1] && (!held || held === "part")}
      <div
        class={["length", { held: held === "part" }]}
        style:left="clamp(44px, {place(middle)}%, 100% - 44px)"
        role="slider"
        tabindex="0"
        aria-label="Move the whole part"
        title="Move the whole part"
        aria-valuemin={range[0]}
        aria-valuemax={range[1]}
        aria-valuenow={chosen[0]}
        aria-valuetext="{clock(chosen[0])} to {clock(chosen[1])}"
        onpointerdown={(e) => grab(e, "part")}
        onpointermove={pull}
        onpointerup={drop}
        onpointercancel={drop}
        onkeydown={(e) => nudge(e, "part")}
      >
        {held === "part" ? clock(chosen[0]) : lasts(chosen[1] - chosen[0])}
      </div>
    {/if}
  {/if}
  {#if hover !== undefined && hover < now}
    {const nothing = $derived(known && !recordedAt(ranges, hover))}
    <div class="hover" style:left="clamp({BOX / 2}px, {place(hover)}%, 100% - {BOX / 2}px)" style:width="{BOX}px">
      {#if !nothing}<div class="glimpse" style:aspect-ratio={ratio}><Glimpse {camera} at={hover} /></div>{/if}
      <span>{pointed && `${pointed}, `}{clock(hover, span < 2 * 60 * MINUTE)}{nothing ? ", not recorded" : recordedAt(damaged, hover) ? ", video damaged" : ""}</span>
    </div>
  {/if}
</div>

<style>
  .bar {
    position: relative;
    height: 76px;
    border-radius: 8px;
    font-size: 13px;
    line-height: 18px;
    cursor: pointer;
    touch-action: pan-y;
    user-select: none;
    -webkit-user-select: none;
  }
  .window {
    position: absolute;
    inset: 0;
    overflow: hidden;
    border-radius: 8px;
  }
  .window > span {
    position: absolute;
  }
  .label {
    top: 0;
    color: var(--mute);
    white-space: nowrap;
    transform: translateX(-50%);
  }
  .recorded {
    top: 30px;
    height: 32px;
    min-width: 1px;
    border-radius: 4px;
    background: var(--rec);
  }
  .broken {
    top: 30px;
    height: 32px;
    min-width: 4px;
    background: repeating-linear-gradient(135deg, var(--card) 0 2px, transparent 2px 6px);
  }
  .gap {
    top: 45px;
    height: 2px;
    background: var(--rec);
    text-align: center;
  }
  .gap span {
    position: relative;
    top: -9px;
    padding: 0 8px;
    background: var(--card);
    color: var(--mute);
    white-space: nowrap;
  }
  .mark {
    top: 66px;
    height: 5px;
    min-width: 5px;
    border-radius: 3px;
    background: var(--ink);
  }
  .flag {
    top: 20px;
    height: 42px;
    min-width: 2px;
    border-left: 2px solid var(--ink);
    background: color-mix(in srgb, var(--ink) 14%, transparent);
  }
  .flag svg {
    display: block;
    fill: var(--ink);
  }
  .chosen {
    top: 25px;
    height: 42px;
    min-width: 4px;
    border: 2px solid var(--ink);
    border-radius: 6px;
  }
  .outside {
    top: 28px;
    height: 46px;
    background: var(--card);
    opacity: 0.6;
  }
  .handle {
    position: absolute;
    top: 21px;
    z-index: 2;
    width: 30px;
    height: 50px;
    cursor: ew-resize;
    touch-action: none;
  }
  /* The place to hold is outside of the part, so that a short one has two of them. */
  .handle.start {
    margin-left: -27px;
    padding-left: 15px;
  }
  .handle.end {
    margin-left: -3px;
  }
  .handle i {
    display: block;
    width: 15px;
    height: 50px;
    border-radius: 6px 3px 3px 6px;
    background: var(--ink);
  }
  .handle.end i {
    border-radius: 3px 6px 6px 3px;
  }
  .handle i::after {
    display: block;
    width: 3px;
    height: 16px;
    margin: 0 auto;
    border-radius: 2px;
    background: var(--on);
    transform: translateY(17px);
    content: "";
  }
  .time,
  .length {
    position: absolute;
    top: 0;
    padding: 0 9px;
    border-radius: 7px;
    background: var(--ink);
    color: var(--on);
    font-size: 12px;
    font-weight: 500;
    line-height: 19px;
    white-space: nowrap;
    transform: translateX(-50%);
  }
  .time {
    top: -21px;
    left: 50%;
  }
  .length {
    z-index: 1;
    cursor: grab;
    touch-action: none;
  }
  .length.held {
    cursor: grabbing;
  }
  /* Fingers need more than what is seen. */
  .length::after {
    position: absolute;
    inset: -12px -8px -4px;
    content: "";
  }
  @media (pointer: coarse) {
    .handle {
      width: 42px;
    }
    .handle.start {
      margin-left: -39px;
      padding-left: 27px;
    }
  }
  .now {
    top: 28px;
    padding-left: 8px;
    border-left: 2px solid var(--ink);
    font-weight: 500;
    line-height: 36px;
  }
  .slit {
    position: absolute;
    top: 18px;
    margin-left: -7px;
    fill: var(--ink);
    stroke: var(--card);
    stroke-width: 2.5;
    pointer-events: none;
  }
  .hover {
    position: absolute;
    bottom: calc(100% + 4px);
    z-index: 5;
    display: grid;
    justify-items: center;
    gap: 6px;
    transform: translateX(-50%);
    pointer-events: none;
  }
  .hover span {
    max-width: 100%;
    padding: 4px 8px;
    border-radius: 6px;
    background: var(--ink);
    color: var(--on);
    text-align: center;
  }
  .glimpse {
    position: relative;
    width: 100%;
    overflow: hidden;
    border: 2px solid var(--card);
    border-radius: 12px;
    background: #18181a;
    box-shadow: 0 6px 24px rgb(0 0 0 / 0.35);
  }
</style>
