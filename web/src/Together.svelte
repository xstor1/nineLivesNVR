<script lang="ts">
  /** The same moment on several cameras, with one time bar for all of them. */
  import { untrack } from "svelte";
  import { getMarks, getRanges, type Mark, type Overview } from "./api.ts";
  import Beside from "./Beside.svelte";
  import { LEAD, markNear, markTitle } from "./events.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import TimeBar from "./TimeBar.svelte";
  import TimePanel from "./TimePanel.svelte";
  import { clock as clockText, DAY, fromDay, HOUR, MINUTE, type Range, recordedAt, SECOND, view, wallColumns, when } from "./time.ts";
  import { advance, MOST, togetherLink, united } from "./together.ts";

  let { overview, names, start }: { overview: Overview; names: string[]; start?: number } = $props();

  const SPANS = [
    ["10 min", 10 * MINUTE],
    ["1 hour", HOUR],
    ["6 hours", 6 * HOUR],
    ["Day", DAY],
  ] as const;
  const SPEEDS = [0.5, 1, 2, 4];
  /** The last seconds reach the disk with some delay. */
  const DELAY = 20 * SECOND;
  /** Nobody waits longer than this for one camera. */
  const PATIENCE = 6000;

  const chosen = $derived(names.filter((n) => overview.cameras.some((c) => c.name === n)).slice(0, MOST));
  const cameras = $derived(chosen.flatMap((n) => overview.cameras.filter((c) => c.name === n)));
  const now = $derived(time.now);
  const oldest = $derived(Math.min(...cameras.map((c) => c.oldest_ms ?? Infinity)));

  // svelte-ignore state_referenced_locally
  let target = $state.raw({ ms: start ?? time.now - MINUTE });
  // svelte-ignore state_referenced_locally
  let clock = $state(target.ms);
  let playing = $state(true);
  let speed = $state(1);
  let span = $state<number>(HOUR);
  let preview = $state<number>();
  let panel = $state(false);
  let note = $state("");
  let box = $state<HTMLElement>();
  let fullscreen = $state(false);
  let [width, height] = $state([1200, 675]);

  // Links and the back button lead elsewhere.
  $effect(() => {
    const to = start;
    if (to === undefined || to === untrack(() => target.ms)) return;
    target = { ms: to };
    clock = to;
  });

  const at = $derived(preview ?? clock);
  const range = $derived(view(at, span));
  const from = $derived(Math.floor(range[0] / HOUR) * HOUR - HOUR);
  const to = $derived(Math.ceil(range[1] / HOUR) * HOUR + HOUR);
  /** What was recorded and seen, by camera. */
  let known = $state.raw<{ range: Range; ranges: Record<string, Range[]>; marks: Record<string, Mark[]> }>();
  $effect(() => {
    const [list, a, b] = [chosen.join(), from, to];
    let active = true;
    const load = async () => {
      const all = list ? list.split(",") : [];
      const [ranges, marks] = await Promise.all([
        Promise.all(all.map((n) => getRanges(n, a, b).catch(() => undefined))),
        Promise.all(all.map((n) => getMarks(n, a, b).catch(() => []))),
      ]);
      if (!active) return;
      const old = known?.ranges ?? {};
      known = {
        range: [a, b],
        // A camera that could not be asked just now has not lost its recordings.
        ranges: Object.fromEntries(all.map((n, i) => [n, ranges[i] ?? old[n] ?? []])),
        marks: Object.fromEntries(all.map((n, i) => [n, marks[i] ?? []])),
      };
    };
    const first = setTimeout(load, untrack(() => known) ? 150 : 0);
    const timer = setInterval(() => b > time.now && !document.hidden && load(), 10_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });
  const ready = $derived(known !== undefined && known.range[0] <= clock && clock < known.range[1] && chosen.every((n) => known?.ranges[n]));
  const recorded = $derived(united(chosen.map((n) => known?.ranges[n] ?? [])));
  const marks = $derived(chosen.flatMap((n) => (known?.marks[n] ?? []).map((m) => ({ ...m, camera: n }))));

  /** Cameras whose video is still loading, and since when. */
  let stalls = $state.raw<Record<string, number>>({});
  function stalled(camera: string, yes: boolean) {
    const { [camera]: _, ...rest } = stalls;
    stalls = yes ? { ...rest, [camera]: performance.now() } : rest;
  }
  let waits = $state(false);
  const running = $derived(playing && ready && !waits && preview === undefined);

  $effect(() => {
    let last = performance.now();
    const timer = setInterval(() => {
      const passed = performance.now() - last;
      last += passed;
      waits = Object.values(stalls).some((since) => last - since < PATIENCE);
      if (!running) return;
      const next = advance(recorded, clock, passed * speed);
      if (next === undefined || next > time.now - DELAY) {
        playing = false;
        note = "This is the end of what was recorded.";
      } else if (next > clock + 5000 * speed) {
        go(next);
        note = "Nothing was recorded in between.";
      } else clock = next;
    }, 100);
    return () => clearInterval(timer);
  });
  $effect(() => {
    if (!note) return;
    const timer = setTimeout(() => (note = ""), 6000);
    return () => clearTimeout(timer);
  });

  function go(ms: number) {
    clock = ms;
    target = { ms: Math.floor(ms) };
    location.replace(togetherLink(chosen, ms));
  }
  let request = 0;
  async function jump(wanted: number) {
    panel = false;
    note = "";
    const id = ++request;
    const ms = Math.min(wanted, time.now - DELAY - SECOND);
    if (known && ms >= known.range[0] && ms < known.range[1] && recordedAt(recorded, ms)) return go(ms);
    const all = await Promise.all(chosen.map((n) => getRanges(n, ms, Math.min(ms + DAY, time.now)).catch(() => [])));
    if (id !== request) return;
    const found = advance(united(all), ms, 0);
    if (found === undefined) return void (note = `Nothing was recorded ${when(ms, now)} or in the day after it.`);
    if (found > ms + SECOND) note = `Nothing was recorded ${when(ms, now)}. This is the next recording.`;
    go(found);
  }
  function pick(ms: number) {
    const begin = markNear(marks, ms, span / 250);
    void jump(begin === undefined ? ms : begin - LEAD);
  }
  function toggleCamera(name: string) {
    const next = chosen.includes(name) ? chosen.filter((n) => n !== name) : [...chosen, name];
    location.replace(togetherLink(next, clock));
  }
  function toggleFull() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void box?.requestFullscreen?.().catch(() => {});
  }
  const back = $derived(cameras[0] ? `#camera/${cameras[0].name}/${Math.floor(clock)}` : "#home");

  function key(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
    const element = event.target instanceof HTMLElement ? event.target : undefined;
    if (element?.closest("dialog")) return;
    if (event.key === "Escape") {
      if (panel) panel = false;
      else if (!document.fullscreenElement) location.hash = back;
      return;
    }
    if (element?.closest("input, select, [role=dialog]")) return;
    const press = event.key.toLowerCase();
    if (press === " " && !element?.closest("button, a")) playing = !playing;
    else if (press === "arrowleft") void jump(clock - 10 * SECOND);
    else if (press === "arrowright") void jump(clock + 10 * SECOND);
    else if (press === "g") panel = true;
    else if (press === "f") toggleFull();
    else return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={key} />
<svelte:document onfullscreenchange={() => (fullscreen = document.fullscreenElement === box)} />

<Header title="Side by side" top={false}>
  {#snippet lead()}
    <a class="button icon" href={back} aria-label="Back to one camera" title="Back to one camera"><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}Recording {fromDay(at, now)}{/snippet}
  {#snippet actions()}
    <!-- An iPhone can only enlarge a single video. -->
    {#if document.fullscreenEnabled}
      <button class="button icon" type="button" aria-label="Full screen" title="Full screen" onclick={toggleFull}><Icon name="full" /></button>
    {/if}
  {/snippet}
</Header>

<section class="card viewer" aria-label="Recordings" bind:this={box}>
  <div
    class="tiles"
    bind:clientWidth={width}
    bind:clientHeight={height}
    style:--columns={fullscreen || width > 640 ? wallColumns(cameras.length, width, height) : cameras.length > 2 ? 2 : 1}
  >
    {#each cameras as c (c.name)}
      <a class="tile" href="#camera/{c.name}/{Math.floor(clock)}" title="Only {c.title}">
        <Beside
          camera={c.name}
          title={c.title}
          ranges={known?.ranges[c.name] ?? []}
          {clock}
          {target}
          {running}
          {speed}
          {preview}
          onstall={(yes) => stalled(c.name, yes)}
        />
      </a>
    {:else}
      <p class="none">Choose the cameras below.</p>
    {/each}
  </div>
  {#if note}<p class="note small mute" role="status">{note}</p>{/if}
  <div class="controls">
    <div class="moves">
      <button class="button" type="button" aria-label="10 seconds back" onclick={() => jump(clock - 10 * SECOND)}>−10 s</button>
      <button class="button main play" type="button" aria-label={playing ? "Pause" : "Play"} onclick={() => (playing = !playing)}>
        <Icon name={playing ? "pause" : "play"} size={26} />
      </button>
      <button class="button" type="button" aria-label="10 seconds forward" onclick={() => jump(clock + 10 * SECOND)}>+10 s</button>
    </div>
    <button
      class="button time digits"
      type="button"
      data-opens-time
      aria-label="Choose day and time, now {clockText(at)}"
      aria-expanded={panel}
      onclick={() => (panel = !panel)}
    >
      <span>{clockText(at, false)}<span class="mute">{clockText(at).slice(5)}</span></span>
      <Icon name="calendar" size={18} />
    </button>
    <select class="button speed" aria-label="Playback speed" title="Playback speed" bind:value={speed}>
      {#each SPEEDS as s (s)}<option value={s}>{s}×</option>{/each}
    </select>
    {#if panel}
      <div class="panel">
        <TimePanel at={clock} {now} oldest={Number.isFinite(oldest) ? oldest : null} onpick={(ms) => jump(ms)} onclose={() => (panel = false)} />
      </div>
    {/if}
    <div class="bar">
      <TimeBar
        camera={chosen[0] ?? ""}
        ratio={cameras[0]?.height ? cameras[0].width / cameras[0].height : undefined}
        at={clock}
        {now}
        bind:span
        bind:preview
        ranges={recorded}
        known={known !== undefined && known.range[0] <= range[0] && known.range[1] >= range[1]}
        marks={marks.map((m) => ({
          from: m.from_ms,
          to: m.to_ms,
          title: `${overview.cameras.find((c) => c.name === m.camera)?.title ?? m.camera}: ${markTitle(m)}`,
        }))}
        onpick={pick}
      />
    </div>
    <div class="choice" role="group" aria-label="Length of the time bar">
      {#each SPANS as [title, length] (title)}
        <button type="button" aria-pressed={span === length} onclick={() => (span = length)}>{title}</button>
      {/each}
    </div>
  </div>
</section>

<section class="card cameras" aria-label="Cameras">
  <h2>Cameras <span class="small mute">{chosen.length} of at most {MOST}</span></h2>
  <div class="chips">
    {#each overview.cameras as c (c.name)}
      {const on = $derived(chosen.includes(c.name))}
      <button
        class={["button", on && "main"]}
        type="button"
        aria-pressed={on}
        disabled={!on && chosen.length >= MOST}
        onclick={() => toggleCamera(c.name)}>{c.title}</button
      >
    {/each}
  </div>
</section>

<style>
  .viewer {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .tiles {
    display: grid;
    flex: 1 0 auto;
    grid-template-columns: repeat(var(--columns), minmax(0, 1fr));
    grid-auto-rows: minmax(0, 1fr);
    gap: 2px;
    height: min(calc((100vw - var(--side) - 64px) * 9 / 16), max(300px, 100dvh - 330px));
    overflow: hidden;
    border-radius: 15px 15px 0 0;
    background: #18181a;
  }
  .viewer:fullscreen .tiles {
    flex: 1 1 0;
    height: auto;
    min-height: 0;
    border-radius: 0;
  }
  .tile {
    position: relative;
    overflow: hidden;
  }
  .none {
    display: grid;
    place-content: center;
    color: #a9a9b2;
  }
  .note {
    padding: 10px 20px 0;
  }
  .controls {
    position: relative;
    display: grid;
    grid-template: "moves time speed" auto "bar bar bar" auto "spans spans spans" auto / 1fr auto 1fr;
    align-items: center;
    gap: 14px 8px;
    padding: 16px 20px 18px;
  }
  .moves {
    display: flex;
    gap: 8px;
  }
  .play {
    width: 60px;
    padding: 0;
  }
  .time {
    grid-auto-flow: column;
    gap: 10px;
    font-size: 24px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }
  .speed {
    justify-self: end;
    width: 84px;
    padding: 0 28px 0 12px;
  }
  .panel {
    position: absolute;
    bottom: calc(100% - 8px);
    left: 50%;
    z-index: 4;
    width: 360px;
    transform: translateX(-50%);
  }
  .bar {
    grid-area: bar;
    min-width: 0;
  }
  .choice {
    grid-area: spans;
    justify-self: center;
  }
  .cameras {
    display: grid;
    gap: 14px;
    padding: 18px 20px 20px;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  @media (max-width: 760px) {
    .tiles {
      grid-auto-rows: auto;
      height: auto;
    }
    .tile {
      aspect-ratio: 16 / 9;
    }
    .none {
      min-height: 200px;
    }
    .controls {
      grid-template: "time speed" auto "bar bar" auto "spans spans" auto "moves moves" auto / 1fr auto;
      padding: 14px 14px 16px;
    }
    .moves {
      grid-area: moves;
      justify-content: center;
    }
    .time {
      justify-self: start;
    }
    .choice {
      justify-self: stretch;
    }
    .choice button {
      min-width: 0;
    }
    .panel {
      position: fixed;
      right: 12px;
      bottom: calc(var(--tabs) + 12px);
      left: 12px;
      width: auto;
      transform: none;
    }
  }
</style>
