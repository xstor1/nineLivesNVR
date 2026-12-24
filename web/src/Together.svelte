<script lang="ts">
  /** The same moment on several cameras, with one time bar for all of them. */
  import { untrack } from "svelte";
  import { getEvents, getMarks, getNewer, getRanges, getRecorded, type Mark, type Overview, type Recorded } from "./api.ts";
  import Beside from "./Beside.svelte";
  import { LEAD, markNear } from "./events.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import Lanes from "./Lanes.svelte";
  import { time } from "./now.svelte.ts";
  import SaveAll from "./SaveAll.svelte";
  import { around, fitting, lasts } from "./save.ts";
  import TimeBar from "./TimeBar.svelte";
  import TimePanel from "./TimePanel.svelte";
  import { clock as clockText, DAY, fromDay, HOUR, MINUTE, type Range, recordedAt, SECOND, view, wallColumns, when } from "./time.ts";
  import { advance, common, eventful, MOST, nextStart, players, PLAYING, type Stage, stage, togetherLink, united } from "./together.ts";

  let { overview, names, start, watches }: { overview: Overview; names: string[]; start?: number; watches: boolean } = $props();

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

  const picked = $derived(names.filter((n) => overview.cameras.some((c) => c.name === n)).slice(0, MOST));
  const cameras = $derived(picked.flatMap((n) => overview.cameras.filter((c) => c.name === n)));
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
  /** The camera on which something happens is large. */
  // svelte-ignore state_referenced_locally
  let follows = $state(names.length > PLAYING);
  /** Times without events are left out. */
  let skips = $state(false);
  /** The part to be saved, and what the time bar shows meanwhile. */
  let chosen = $state.raw<Range>();
  let centre = $state<number>();
  let trimming = $state<number>();

  // Links and the back button lead elsewhere.
  $effect(() => {
    const to = start;
    if (to === undefined || to === untrack(() => target.ms)) return;
    target = { ms: to };
    clock = to;
  });

  const at = $derived(trimming ?? preview ?? clock);
  const range = $derived(view(span >= DAY ? (preview ?? clock) : (centre ?? preview ?? clock), span));
  const from = $derived(Math.floor(range[0] / HOUR) * HOUR - HOUR);
  const to = $derived(Math.ceil(range[1] / HOUR) * HOUR + HOUR);
  /** What was recorded and seen, by camera. */
  let known = $state.raw<{ range: Range; ranges: Record<string, Range[]>; damaged: Record<string, Range[]>; marks: Record<string, Mark[]> }>();
  /** As text, because the list is a new one whenever the overview comes, and then nothing has to be asked again. */
  const chosenNames = $derived(picked.join());
  $effect(() => {
    const [list, a, b] = [chosenNames, from, to];
    let active = true;
    const last = new Map<string, { asked: number; result: Recorded }>();
    const ask = async (name: string) => {
      const [asked, before] = [time.now, last.get(name)];
      const result = await (before ? getNewer(before.result, name, before.asked, [a, b]) : getRecorded(name, a, b));
      last.set(name, { asked, result });
      return result;
    };
    const load = async () => {
      const all = list ? list.split(",") : [];
      const [recorded, marks] = await Promise.all([
        Promise.all(all.map((n) => ask(n).catch(() => undefined))),
        Promise.all(all.map((n) => getMarks(n, a, b).catch(() => undefined))),
      ]);
      if (!active) return;
      const old = known;
      known = {
        range: [a, b],
        // A camera that could not be asked just now has not lost its recordings.
        ranges: Object.fromEntries(all.map((n, i) => [n, recorded[i]?.ranges ?? old?.ranges[n] ?? []])),
        damaged: Object.fromEntries(all.map((n, i) => [n, recorded[i]?.damaged ?? old?.damaged[n] ?? []])),
        marks: Object.fromEntries(all.map((n, i) => [n, marks[i] ?? old?.marks[n] ?? []])),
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
  const ready = $derived(known !== undefined && known.range[0] <= clock && clock < known.range[1] && picked.every((n) => known?.ranges[n]));
  const recorded = $derived(united(picked.map((n) => known?.ranges[n] ?? [])));
  const marks = $derived(known?.marks ?? {});
  const all = $derived(picked.flatMap((n) => marks[n] ?? []));
  const detected = $derived(cameras.some((c) => c.detect !== null) && Boolean(overview.analyzer?.seen_ms));
  /** Where the clock runs. */
  const way = $derived(skips && detected ? common(recorded, eventful(all)) : recorded);

  let plays = $state.raw<string[]>([]);
  let large = $state.raw<Stage>();
  $effect(() => {
    const [names, seen, ms, factor, follow] = [picked, marks, clock, speed, follows];
    untrack(() => {
      large = stage(names, seen, ms, factor, large);
      const next = players(names, seen, ms, factor, plays, follow ? large?.camera : undefined);
      if (next.join() !== plays.join()) plays = next;
    });
  });
  const front = $derived(follows && cameras.length > 1 ? large?.camera : undefined);

  /** Cameras whose video is still loading, and since when. */
  let stalls = $state.raw<Record<string, number>>({});
  function stalled(camera: string, yes: boolean) {
    const { [camera]: _, ...rest } = stalls;
    stalls = yes ? { ...rest, [camera]: performance.now() } : rest;
  }
  /** A camera that joins while others play must not stop them. */
  const joins: Record<string, number> = {};
  $effect(() => {
    for (const name of plays) joins[name] ??= untrack(() => running) ? performance.now() : -Infinity;
    for (const name of Object.keys(joins)) if (!plays.includes(name)) delete joins[name];
  });
  let waits = $state(false);
  /** Columns of small pictures beside the large one. */
  const sides = $derived(cameras.length > 9 ? 3 : cameras.length > 5 ? 2 : 1);
  const running = $derived(playing && ready && !waits && preview === undefined);

  $effect(() => {
    let last = performance.now();
    const timer = setInterval(() => {
      const passed = performance.now() - last;
      last += passed;
      waits = Object.entries(stalls).some(([name, since]) => last - since < PATIENCE && since - (joins[name] ?? -Infinity) > PATIENCE);
      if (!running) return;
      const next = advance(way, clock, passed * speed);
      if (next === undefined && way !== recorded) void nextEvent();
      else if (next === undefined || next > time.now - DELAY) {
        playing = false;
        note = "This is the end of what was recorded.";
      } else if (next > clock + 5000 * speed) {
        note = way === recorded ? "Nothing was recorded in between." : `${lasts(next - clock)} without events left out.`;
        go(next);
      } else clock = next;
    }, 100);
    return () => clearInterval(timer);
  });
  $effect(() => {
    if (!note) return;
    const timer = setTimeout(() => (note = ""), 6000);
    return () => clearTimeout(timer);
  });

  let asking = false;
  /** Farther away than what the time bar knows. */
  async function nextEvent() {
    if (asking) return;
    asking = true;
    const cameras = picked.join();
    const page = (after: string) => getEvents(`camera=${cameras}`, { after, limit: 1 }).catch(() => undefined);
    const next = await nextStart(page, clock, LEAD);
    asking = false;
    if (!running || !skips) return;
    if (typeof next === "number") {
      const left = next - clock;
      go(next);
      note = `${lasts(left)} without events left out.`;
    } else {
      playing = false;
      note = next !== "failed" ? "There is no later event." : "The events cannot be read right now. Try again in a moment.";
    }
  }

  function go(ms: number) {
    clock = ms;
    target = { ms: Math.floor(ms) };
    if (centre !== undefined && (ms < range[0] || ms > range[1])) centre = ms;
    location.replace(togetherLink(picked, ms));
  }
  let request = 0;
  async function jump(wanted: number) {
    panel = false;
    note = "";
    const id = ++request;
    const ms = Math.min(wanted, time.now - DELAY - SECOND);
    if (known && ms >= known.range[0] && ms < known.range[1] && recordedAt(recorded, ms)) return go(ms);
    const all = await Promise.all(picked.map((n) => getRanges(n, ms, Math.min(ms + DAY, time.now)).catch(() => [])));
    if (id !== request) return;
    const found = advance(united(all), ms, 0);
    if (found === undefined) return void (note = `Nothing was recorded ${when(ms, now)} or in the day after it.`);
    if (found > ms + SECOND) note = `Nothing was recorded ${when(ms, now)}. This is the next recording.`;
    go(found);
  }
  /** `camera` is the one whose row was pressed. */
  async function pick(ms: number, camera?: string) {
    const near = camera === undefined ? all : (marks[camera] ?? []);
    const begin = markNear(near.toSorted((a, b) => a.from_ms - b.from_ms), ms, span / 250);
    await jump(begin === undefined ? ms : begin - LEAD);
    if (camera !== undefined) large = { camera, since: clock };
  }
  function toggleCamera(name: string) {
    choose(picked.includes(name) ? picked.filter((n) => n !== name) : [...picked, name]);
  }
  function choose(next: string[]) {
    if (next.length > PLAYING && picked.length <= PLAYING) follows = true;
    location.replace(togetherLink(next, clock));
  }
  let usual = HOUR as number;
  function toggleSave() {
    if (chosen) {
      [chosen, centre, trimming] = [undefined, undefined, undefined];
      span = usual;
      return;
    }
    usual = span;
    chosen = around(clock, now);
    span = fitting(chosen[1] - chosen[0], span, SPANS.map(([, length]) => length));
    centre = (chosen[0] + chosen[1]) / 2;
  }
  const saved = $derived(chosen ? cameras.filter((c) => common(known?.ranges[c.name] ?? [], [chosen ?? [0, 0]]).length) : []);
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
      else if (chosen) toggleSave();
      else if (!document.fullscreenElement) location.hash = back;
      return;
    }
    if (element?.closest("input, select, [role=dialog]")) return;
    const press = event.key.toLowerCase();
    if (press === " " && !element?.closest("button, a")) playing = !playing;
    else if (press === "arrowleft") void jump(clock - 10 * SECOND);
    else if (press === "arrowright") void jump(clock + 10 * SECOND);
    else if (press === "g") panel = true;
    else if (press === "s") toggleSave();
    else if (press === "e" && detected) skips = !skips;
    else if (press === "t") follows = !follows;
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
    <button class="button icon" type="button" aria-label="Save from all cameras" title="Save from all cameras" aria-pressed={chosen !== undefined} disabled={!cameras.length} onclick={toggleSave}
      ><Icon name="save" /></button
    >
    {#if document.fullscreenEnabled}
      <button class="button icon" type="button" aria-label="Full screen" title="Full screen" onclick={toggleFull}><Icon name="full" /></button>
    {/if}
  {/snippet}
</Header>

<section class="card viewer" aria-label="Recordings" bind:this={box} style:--lanes="{Math.min(26 * cameras.length, 240) + (chosen ? 80 : 0)}px">
  <div
    class={["tiles", { follows: front !== undefined }]}
    bind:clientWidth={width}
    bind:clientHeight={height}
    style:--columns={fullscreen || width > 640 ? wallColumns(cameras.length, width, height) : cameras.length > 6 ? 3 : cameras.length > 2 ? 2 : 1}
    style:--small={sides}
    style:--rows={Math.max(Math.ceil((cameras.length - 1) / sides), 3)}
  >
    {#each cameras as c (c.name)}
      <a class={["tile", { large: c.name === front }]} href="#camera/{c.name}/{Math.floor(clock)}" title="Only {c.title}">
        <Beside
          camera={c.name}
          title={c.title}
          plays={plays.includes(c.name)}
          ranges={known?.ranges[c.name] ?? []}
          damaged={known?.damaged[c.name] ?? []}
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
        camera={front ?? picked[0] ?? ""}
        ratio={cameras[0]?.height ? cameras[0].width / cameras[0].height : undefined}
        at={clock}
        {now}
        bind:span
        bind:preview
        ranges={recorded}
        known={known !== undefined && known.range[0] <= range[0] && known.range[1] >= range[1]}
        bind:chosen
        bind:centre
        bind:trimming
        onpick={(ms) => void pick(ms)}
      />
      <Lanes
        lanes={cameras.map((c) => ({ camera: c.name, title: c.title, ranges: known?.ranges[c.name] ?? [], damaged: known?.damaged[c.name] ?? [], marks: marks[c.name] ?? [] }))}
        {range}
        at={preview ?? clock}
        large={front}
        onpick={(camera, ms) => void pick(ms, camera)}
      />
      {#if chosen}<SaveAll cameras={saved} {chosen} damaged={known?.damaged ?? {}} keeps={overview.exports && !watches} onclose={toggleSave} />{/if}
    </div>
    <div class="ways">
      {#if detected}
        <button class="button" type="button" aria-pressed={skips} title="Play only where one of the cameras saw something (E)" onclick={() => (skips = !skips)}
          >Only events</button
        >
      {/if}
      {#if cameras.length > 1}
        <button class="button" type="button" aria-pressed={follows} title="The camera on which something happens becomes large (T)" onclick={() => (follows = !follows)}
          >Follow</button
        >
      {/if}
    </div>
    <div class="choice" role="group" aria-label="Length of the time bar">
      {#each SPANS as [title, length] (title)}
        <button
          type="button"
          aria-pressed={span === length}
          onclick={() => {
            span = length;
            if (chosen) centre = (chosen[0] + chosen[1]) / 2;
          }}>{title}</button
        >
      {/each}
    </div>
  </div>
</section>

<section class="card cameras" aria-label="Cameras">
  <h2>Cameras <span class="small mute">{picked.length > PLAYING ? `${PLAYING} play at a time: those that see something` : ""}</span></h2>
  <div class="chips">
    {#if overview.cameras.length > 1}
      {const every = $derived(overview.cameras.slice(0, MOST).map((c) => c.name))}
      <button class={["button", picked.length === every.length && "main"]} type="button" onclick={() => choose(every)}>All</button>
    {/if}
    {#each overview.cameras as c (c.name)}
      {const on = $derived(picked.includes(c.name))}
      <button
        class={["button", on && "main"]}
        type="button"
        aria-pressed={on}
        disabled={!on && picked.length >= MOST}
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
    height: min(calc((100vw - var(--side) - 64px) * 9 / 16), max(300px, 100dvh - 346px - var(--lanes)));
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
    grid-template: "moves time speed" auto "bar bar bar" auto "ways ways spans" auto / 1fr auto 1fr;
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
    display: grid;
    gap: 10px;
    min-width: 0;
  }
  .ways {
    grid-area: ways;
    display: flex;
    gap: 8px;
  }
  .choice {
    grid-area: spans;
    justify-self: end;
  }
  .follows {
    grid-template-columns: minmax(0, 1fr) repeat(var(--small), minmax(0, 21%));
    grid-template-rows: repeat(var(--rows), minmax(0, 1fr));
  }
  .follows .large {
    grid-area: 1 / 1 / -1 / 2;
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
    .follows {
      grid-template-columns: repeat(3, minmax(0, 1fr));
      grid-template-rows: none;
    }
    .follows .large {
      grid-area: 1 / 1 / 2 / -1;
    }
    .ways {
      justify-content: center;
    }
    .none {
      min-height: 200px;
    }
    .controls {
      grid-template: "time speed" auto "bar bar" auto "spans spans" auto "moves moves" auto "ways ways" auto / 1fr auto;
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
