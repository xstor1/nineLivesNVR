<script lang="ts">
  import { getEvents, getRanges, type Camera, type Found, type Overview } from "./api.ts";
  import Cat from "./Cat.svelte";
  import { eventNear, LEAD, nameOf } from "./events.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import type { LiveState } from "./live.ts";
  import LiveVideo from "./LiveVideo.svelte";
  import { time } from "./now.svelte.ts";
  import Picture from "./Picture.svelte";
  import Player from "./Player.svelte";
  import SaveBar from "./SaveBar.svelte";
  import { around } from "./save.ts";
  import { isOffline, lastSeen, offlineSince, summary, trouble } from "./status.ts";
  import TimeBar from "./TimeBar.svelte";
  import {
    clock,
    DAY,
    fullDay,
    HOUR,
    MINUTE,
    moment,
    nearestRecorded,
    type Range,
    SECOND,
    view,
  } from "./time.ts";
  import TimePanel from "./TimePanel.svelte";

  interface Props {
    overview: Overview;
    camera: Camera;
    /** The moment in the address; live without it. */
    start?: number;
    onlogout?: () => void;
  }
  let { overview, camera, start, onlogout }: Props = $props();

  const SPANS = [
    ["10 min", 10 * MINUTE],
    ["1 hour", HOUR],
    ["6 hours", 6 * HOUR],
    ["Day", DAY],
  ] as const;
  const SPEEDS = [0.25, 0.5, 1, 2, 4, 8];
  /** Closer to the present than this, live video is shown instead. */
  const LIVE_MS = 4 * SECOND;

  const name = $derived(camera.name);
  const now = $derived(time.now);
  const offline = $derived(isOffline(camera));
  const health = $derived(summary(overview));

  // svelte-ignore state_referenced_locally
  let target = $state.raw(start === undefined ? undefined : { ms: start });
  let current = $state<number>();
  let preview = $state<number>();
  let playing = $state(true);
  let speed = $state(1);
  let span = $state<number>(HOUR);
  let panel = $state(false);
  /** The part of the recording to be saved. */
  let chosen = $state.raw<Range>();
  let ranges = $state.raw<Range[]>([]);
  let known = $state.raw<{ camera: string; range: Range }>();
  /** The small picture is often squeezed. */
  const shape = $derived(camera.height ? camera.width / camera.height : undefined);
  let events = $state.raw<Found[]>([]);
  let note = $state<{ text: string; to?: number; label?: string }>();
  let small = $state<LiveState>("loading");
  let smallShown = $state(false);
  let full = $state<LiveState>("loading");
  let fullShown = $state(false);
  // What one camera cannot do says nothing about the next one.
  $effect.pre(() => {
    void name;
    full = "loading";
    fullShown = false;
  });
  let player = $state<Player>();
  let box = $state<HTMLElement>();
  let fullscreen = $state(false);

  const warned = $derived(health.bad && overview.recorder.running && health.camera !== camera);
  const live = $derived(target === undefined);
  // Without a picture the last moment that was seen is more useful than now.
  const at = $derived(target ? (current ?? target.ms) : offline ? (lastSeen(camera) ?? now) : now);
  const shown = $derived(preview ?? at);

  // The address decides, so that the back button and links work.
  $effect(() => {
    if (start === undefined) target = undefined;
    else if (start !== target?.ms) {
      target = { ms: start };
      current = undefined;
    }
  });

  // Whole hours, so that playback does not ask again every second.
  const from = $derived(Math.floor(view(shown, span)[0] / HOUR) * HOUR - HOUR);
  const to = $derived(Math.ceil(view(shown, span)[1] / HOUR) * HOUR + HOUR);
  $effect(() => {
    const [camera, range]: [string, Range] = [name, [from, to]];
    let active = true;
    const load = async () => {
      const result = await getRanges(camera, ...range).catch(() => undefined);
      if (!active || !result) return;
      ranges = result;
      known = { camera, range };
    };
    // A finger on the bar passes many hours; only where it rests matters.
    const first = setTimeout(load, known?.camera === camera ? 150 : 0);
    const timer = setInterval(() => range[1] > time.now && load(), 15_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });
  const detected = $derived(camera.detect !== null && Boolean(overview.analyzer?.seen_ms));
  $effect(() => {
    if (!detected) return void (events = []);
    const query = `camera=${name}&from=${from}&to=${to}`;
    let active = true;
    const load = async () => {
      const page = await getEvents(query, { limit: 500 }).catch(() => undefined);
      if (active && page) events = page.events;
    };
    const first = setTimeout(load, 150);
    const timer = setInterval(load, 10_000);
    return () => {
      active = false;
      clearTimeout(first);
      clearInterval(timer);
    };
  });
  /** A mark on the bar is a few points wide, so what is close to it means it. */
  function pick(ms: number) {
    const event = eventNear(events, ms, span / 250);
    void play(event ? event.start_ms - LEAD : ms, { quiet: event !== undefined });
  }

  // What is being recorded right now is not in the last answer yet.
  const recorded = $derived.by((): Range[] => {
    if (known?.camera !== name) return [];
    const last = ranges.at(-1);
    if (!last || camera.state !== "recording" || now - last[1] > 40 * SECOND) return ranges;
    return [...ranges.slice(0, -1), [last[0], now]];
  });

  let noteTimer: ReturnType<typeof setTimeout> | undefined;
  function say(text: string, to?: number, label = `Back to ${moment(to ?? 0, now)}`) {
    clearTimeout(noteTimer);
    note = text || to !== undefined ? { text, to, label } : undefined;
    noteTimer = setTimeout(() => (note = undefined), 12_000);
  }

  /** Moments chosen one after another would only fill the back button. */
  const address = (to: string) => location.replace(`#camera/${to}`);

  function goLive() {
    if (offline) return;
    playing = true;
    current = undefined;
    target = undefined;
    note = undefined;
    address(name);
  }

  let request = 0;
  async function play(wanted: number, { quiet = false } = {}) {
    panel = false;
    const id = ++request;
    const present = time.now;
    if (wanted > present - LIVE_MS && playing && !offline) return goLive();
    const before = target ? at : undefined;
    const camera = name;
    const found = await getRanges(camera, wanted - MINUTE, Math.min(wanted + DAY, present + MINUTE)).catch(
      () => undefined,
    );
    if (id !== request || camera !== name) return;
    if (!found) return say("The recorder does not answer. Try again in a moment.");
    let ms = nearestRecorded(found, wanted);
    const end = found.at(-1)?.[1];
    // The last seconds reach the disk with a small delay.
    if (ms === undefined && end !== undefined && wanted - end < 15 * SECOND) ms = Math.max(end - SECOND, 0);
    if (ms === undefined) {
      const newest = overview.cameras.find((c) => c.name === camera)?.newest_ms ?? undefined;
      const text = `Nothing was recorded at ${moment(wanted, present)} or in the day after it.`;
      if (newest === undefined || newest > wanted) return say(text);
      return say(text, newest - 30 * SECOND, "Watch the last recording");
    }
    ms = Math.floor(ms);
    const far = before !== undefined && Math.abs(ms - before) > MINUTE;
    const back = far && !quiet ? before : undefined;
    const skipped = ms - wanted > 2 * SECOND && !quiet;
    say(skipped ? `Nothing was recorded at ${moment(wanted, present)}. This is the next recording.` : "", back);
    current = ms;
    target = { ms };
    address(`${name}/${ms}`);
  }

  let missed = 0;
  /** A link or another camera may lead to a time without a recording. */
  function missing(ms: number) {
    // Asked once only: what the index knows may still be impossible to play.
    if (missed === ms) return;
    missed = ms;
    void play(ms);
  }

  function toggle() {
    if (live) {
      playing = offline;
      void play(offline ? at - 30 * SECOND : now - LIVE_MS, { quiet: true });
    } else {
      playing = !playing;
    }
  }

  const followed = $derived(live ? "" : `/${Math.floor(at)}`);
  function choose(event: MouseEvent, to: string) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    address(`${to}${followed}`);
  }

  /** Only false if that is certain. */
  function hasVideo([from, to]: Range): boolean {
    if (known?.camera !== name || from < known.range[0] || to > known.range[1]) return true;
    return recorded.some(([a, b]) => b > from && a < to);
  }
  function openSave() {
    chosen = chosen ? undefined : around(at, now);
  }
  /** As large as the camera sends it, and never squeezed. */
  async function picture(): Promise<Blob | undefined> {
    const videos = [...(box?.querySelectorAll<HTMLVideoElement>(".screen video") ?? [])];
    const video = videos.findLast((v) => v.videoWidth > 0 && v.readyState >= 2);
    if (!video) return undefined;
    const canvas = document.createElement("canvas");
    canvas.width = shape ? Math.round(video.videoHeight * shape) : video.videoWidth;
    canvas.height = video.videoHeight;
    canvas.getContext("2d")?.drawImage(video, 0, 0, canvas.width, canvas.height);
    return new Promise((done) => canvas.toBlob((blob) => done(blob ?? undefined), "image/jpeg", 0.95));
  }

  function toggleFullscreen() {
    if (document.fullscreenElement) return void document.exitFullscreen();
    if (box?.requestFullscreen) return void box.requestFullscreen().catch(() => {});
    // iPhones can only enlarge the video itself.
    const video = box?.querySelector("video") as unknown as { webkitEnterFullscreen?: () => void } | null;
    video?.webkitEnterFullscreen?.();
  }

  let digits = "";
  let digitTimer: ReturnType<typeof setTimeout> | undefined;
  function number(key: string) {
    clearTimeout(digitTimer);
    digits += key;
    const pick = () => {
      const chosen = overview.cameras[Number(digits) - 1];
      digits = "";
      if (chosen) address(`${chosen.name}${followed}`);
    };
    // 1 may be the beginning of 12, so wait for the rest when that is possible.
    if (Number(digits) * 10 > overview.cameras.length) pick();
    else digitTimer = setTimeout(pick, 700);
  }

  function key(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
    const element = event.target instanceof HTMLElement ? event.target : undefined;
    if (event.key === "Escape") {
      if (panel) panel = false;
      else if (chosen) chosen = undefined;
      else if (!document.fullscreenElement) location.hash = "";
      return;
    }
    if (element?.closest("input, select, dialog, [role=dialog]")) return;
    const press = event.key.toLowerCase();
    if (press === " " && !element?.closest("button, a")) toggle();
    else if (press === "arrowleft") void play(at - 10 * SECOND, { quiet: true });
    else if (press === "arrowright") void play(at + 10 * SECOND, { quiet: true });
    else if (press === "," && !live) player?.step(-1);
    else if (press === "." && !live) player?.step(1);
    else if (press === "g") panel = true;
    else if (press === "l") goLive();
    else if (press === "f") toggleFullscreen();
    else if (press === "s" && camera.newest_ms !== null) openSave();
    else if (press === "e" && detected) location.hash = `events?camera=${name}`;
    else if (/^\d$/.test(press)) number(press);
    else return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={key} />
<svelte:document onfullscreenchange={() => (fullscreen = document.fullscreenElement === box)} />

{#snippet notice(inside: boolean)}
  {#if health.bad && overview.recorder.running}
    <a class={["notice", inside ? "inside" : "card"]} href={health.camera ? `#camera/${health.camera.name}` : "#"}>
      <Cat size={24} asleep />
      <span>
        <b>{health.title}</b>
        {#if health.camera && isOffline(health.camera) && lastSeen(health.camera)}since {moment(lastSeen(health.camera) ?? 0, now)}{/if}
      </span>
    </a>
  {/if}
{/snippet}

<Header title={camera.title} {onlogout}>
  {#snippet lead()}
    <a class="button icon" href="#home" aria-label="Back to all cameras" title="Back to all cameras"><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}
    {#if !live}Recording from {fullDay(shown)}
    {:else if offline}<span class="red">{offlineSince(camera, now)}</span>, trying again by itself
    {:else}Live now{/if}
  {/snippet}
  {#snippet actions()}
    {#if detected}<a class="button" href="#events?camera={name}">Events</a>{/if}
    <button
      class="button icon"
      type="button"
      aria-label="Save video or picture"
      title="Save video or picture"
      aria-pressed={chosen !== undefined}
      disabled={camera.newest_ms === null}
      onclick={openSave}><Icon name="save" /></button
    >
    <button class="button icon" type="button" aria-label="Full screen" title="Full screen" onclick={toggleFullscreen}>
      <Icon name="full" />
    </button>
  {/snippet}
</Header>

{#if warned}{@render notice(false)}{/if}

<div class={["columns", warned && "warned"]}>
  <section class="card viewer" aria-label={camera.title} bind:this={box}>
    <div class={["screen", live && offline && "empty"]}>
      {#if target}
        <Player
          bind:this={player}
          bind:playing
          camera={name}
          {target}
          {speed}
          ontime={(ms) => (current = ms)}
          onend={(ms) => play(ms + SECOND, { quiet: true })}
          onmissing={missing}
        />
      {:else if offline}
        <div class="help">
          <Cat size={72} asleep />
          <h2>{lastSeen(camera) === null ? "No picture yet" : `No picture since ${moment(lastSeen(camera) ?? 0, now)}`}</h2>
          <ol>
            <li>Check that the camera has power.</li>
            <li>Check its network cable or Wi-Fi.</li>
            <li>Wait a minute. It reconnects by itself.</li>
            <li>Still offline? Call the person who set it up.</li>
          </ol>
          {#if camera.error}<p class="small mute">For them: {camera.error}</p>{/if}
          {#if camera.newest_ms !== null}
            <button class="button" type="button" onclick={toggle}>Watch the last recording</button>
          {/if}
        </div>
      {:else}
        {#key name}
          {#if !fullShown}
            <LiveVideo camera={name} contain ratio={shape} bind:shown={smallShown} bind:status={small} />
          {/if}
          {#if full !== "unsupported"}
            <LiveVideo camera={name} full contain ratio={shape} bind:shown={fullShown} bind:status={full} />
          {/if}
        {/key}
        {#if !smallShown && !fullShown}
          <p class="message">
            {small === "unsupported"
              ? "This browser cannot show the picture of this camera. Try another one, such as Safari or Edge."
              : small === "unavailable"
                ? "No live picture. Trying again."
                : "Connecting…"}
          </p>
        {/if}
      {/if}
      {#if note}
        <div class="note" role="status">
          {#if note.text}<span>{note.text}</span>{/if}
          {#if note.to !== undefined}
            <button type="button" onclick={() => play(note?.to ?? now, { quiet: true })}>{note.label}</button>
          {/if}
        </div>
      {/if}
    </div>
    {#if fullscreen}{@render notice(true)}{/if}

    <div class="controls">
      <div class="moves">
        <button class="button" type="button" aria-label="10 seconds back" onclick={() => play(at - 10 * SECOND, { quiet: true })}>−10 s</button>
        <button class="button main play" type="button" aria-label={playing && !(live && offline) ? "Pause" : "Play"} onclick={toggle}>
          <Icon name={playing && !(live && offline) ? "pause" : "play"} size={26} />
        </button>
        <button
          class="button"
          type="button"
          aria-label="10 seconds forward"
          disabled={live}
          onclick={() => play(at + 10 * SECOND, { quiet: true })}>+10 s</button
        >
      </div>
      <button
        class="button time digits"
        type="button"
        data-opens-time
        aria-label="Choose day and time, now {clock(shown)}"
        aria-expanded={panel}
        onclick={() => (panel = !panel)}
      >
        <span>{clock(shown, false)}<span class="mute">{clock(shown).slice(5)}</span></span>
        <Icon name="calendar" size={18} />
      </button>
      <select class="button speed" aria-label="Playback speed" title="Playback speed" bind:value={speed} disabled={live}>
        {#each SPEEDS as s (s)}<option value={s}>{s}×</option>{/each}
      </select>
      <button
        class={["button", "live", live && !offline && "main"]}
        type="button"
        aria-pressed={live && !offline}
        disabled={offline}
        onclick={goLive}
      >
        {live && !offline ? "Live" : "Go to live"}
      </button>
      {#if panel}
        <div class="panel">
          <TimePanel {at} {now} oldest={camera.oldest_ms} onpick={(ms) => play(ms)} onclose={() => (panel = false)} />
        </div>
      {/if}
      <div class="bar">
        <TimeBar
          {at}
          {now}
          bind:span
          bind:preview
          ranges={recorded}
          known={known?.camera === name && known.range[0] <= view(shown, span)[0] && known.range[1] >= view(shown, span)[1]}
          {chosen}
          marks={events.map((e) => ({ from: e.start_ms, to: e.last_ms, title: nameOf(e) }))}
          onpick={pick}
        />
        {#if chosen}
          <div class="saving">
            <SaveBar
              camera={name}
              title={camera.title}
              {at}
              {now}
              bind:chosen
              recorded={hasVideo(chosen)}
              {picture}
              onclose={() => (chosen = undefined)}
            />
          </div>
        {/if}
      </div>
      <div class="choice" role="group" aria-label="Length of the time bar">
        {#each SPANS as [title, length] (title)}
          <button type="button" aria-pressed={span === length} onclick={() => (span = length)}>{title}</button>
        {/each}
      </div>
    </div>
  </section>

  <nav class="card" aria-label="Cameras">
    <h2 class="small mute">Live now</h2>
    {#each overview.cameras as c, i (c.name)}
      <a href="#camera/{c.name}{followed}" aria-current={c.name === name} onclick={(e) => choose(e, c.name)}>
        <span class="thumb"><Picture camera={c} count={overview.cameras.length} tiny /></span>
        <span class="name">{c.title}{#if trouble(c, now)}<span class="small red">{isOffline(c) ? "Offline" : "Not being saved"}</span>{/if}</span>
        <span class="small mute number" aria-hidden="true">{i + 1}</span>
      </a>
    {/each}
  </nav>
</div>

<style>
  .notice {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 44px;
    padding: 8px 14px;
    border-radius: 12px;
    --behind: var(--card);
  }
  .notice.inside {
    border-radius: 0;
    border-bottom: 1px solid var(--line);
  }
  .notice :global(svg),
  .notice b {
    color: var(--red);
  }
  .notice b {
    font-weight: 500;
  }
  .notice.card:hover {
    border-color: var(--edge);
  }
  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 290px;
    align-items: start;
    gap: 16px;
    /* Everything around the picture, so that the controls stay on the screen. */
    --rest: 338px;
  }
  .columns.warned {
    --rest: 402px;
  }
  .viewer {
    min-width: 0;
  }
  .screen {
    position: relative;
    height: min(calc((100vw - 370px) * 9 / 16), max(260px, 100dvh - var(--rest)));
    overflow: hidden;
    border-radius: 15px 15px 0 0;
    background: #18181a;
  }
  .screen.empty {
    height: auto;
    min-height: min(calc((100vw - 370px) * 9 / 16), max(260px, 100dvh - var(--rest)));
    display: grid;
    background: var(--fill);
  }
  .message {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    padding: 24px;
    color: #f2f2f3;
    text-align: center;
  }
  .help {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 14px;
    padding: 24px;
    --behind: var(--fill);
  }
  ol {
    margin: 0;
    padding-left: 22px;
    line-height: 28px;
  }
  .note {
    position: absolute;
    bottom: 14px;
    left: 50%;
    display: flex;
    align-items: center;
    gap: 14px;
    width: max-content;
    max-width: calc(100% - 28px);
    min-height: 44px;
    padding: 6px 6px 6px 16px;
    border-radius: 12px;
    background: rgb(17 17 19 / 0.86);
    color: #f2f2f3;
    transform: translateX(-50%);
  }
  .note span {
    padding-right: 10px;
  }
  .note button {
    height: 36px;
    margin-left: -10px;
    padding: 0 12px;
    border: 1px solid #85858e;
    border-radius: 8px;
    background: none;
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }
  .note span + button {
    margin-left: 0;
  }
  .controls {
    position: relative;
    display: grid;
    grid-template: "moves time speed live" auto "bar bar bar bar" auto "spans spans spans spans" auto / 1fr auto 1fr auto;
    align-items: center;
    gap: 14px 8px;
    padding: 16px 20px 18px;
  }
  .moves {
    grid-area: moves;
    display: flex;
    gap: 8px;
  }
  .play {
    width: 60px;
    padding: 0;
  }
  .time {
    grid-area: time;
    grid-auto-flow: column;
    gap: 10px;
    font-size: 24px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }
  .speed {
    grid-area: speed;
    justify-self: end;
    width: 78px;
    padding: 0 8px;
  }
  .live {
    grid-area: live;
    min-width: 98px;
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
  .saving {
    margin-top: 14px;
  }
  .choice {
    grid-area: spans;
    justify-self: center;
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: calc(100dvh - 112px);
    padding: 8px;
    overflow-y: auto;
  }
  nav h2 {
    padding: 4px 8px 2px;
    font-weight: 400;
  }
  nav a {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px;
    border-radius: 12px;
  }
  nav a:hover,
  nav a[aria-current="true"] {
    background: var(--fill);
  }
  nav a[aria-current="true"] .name {
    font-weight: 500;
  }
  nav a[aria-current="true"] .thumb {
    --fill: var(--line);
  }
  .thumb {
    flex: none;
    width: 104px;
    aspect-ratio: 16 / 9;
    overflow: hidden;
    border-radius: 8px;
  }
  .name {
    flex: 1;
    min-width: 0;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }
  .name .red {
    display: block;
  }
  .viewer:fullscreen {
    display: flex;
    flex-direction: column;
    border: 0;
    border-radius: 0;
  }
  .viewer:fullscreen .screen {
    flex: 1;
    height: auto;
    min-height: 0;
    border-radius: 0;
  }
  @media (max-width: 1080px) {
    .columns {
      grid-template-columns: minmax(0, 1fr);
    }
    .screen,
    .screen.empty {
      height: min(calc((100vw - 34px) * 9 / 16), max(200px, 100dvh - 300px));
    }
    .screen.empty {
      height: auto;
      min-height: 0;
    }
    nav {
      flex-direction: row;
      gap: 12px;
      margin: 0 -16px;
      padding: 2px 16px 8px;
      border: 0;
      border-radius: 0;
      background: none;
      overflow-x: auto;
    }
    nav h2,
    .number {
      display: none;
    }
    nav a {
      flex: none;
      flex-direction: column;
      align-items: stretch;
      gap: 7px;
      width: 140px;
    }
    .thumb {
      width: 124px;
    }
    .name {
      font-size: 13px;
    }
  }
  @media (max-width: 760px) {
    .controls {
      grid-template: "time live" auto "bar bar" auto "spans spans" auto "moves speed" auto / 1fr auto;
      padding: 14px 14px 16px;
    }
    .moves .button {
      padding: 0 10px;
    }
    .moves .play {
      width: 52px;
      padding: 0;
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
      bottom: 12px;
      left: 12px;
      width: auto;
      transform: none;
    }
    .note {
      padding-left: 12px;
      font-size: 13px;
    }
  }
</style>
