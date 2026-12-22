<script lang="ts">
  import { getRanges, type Camera } from "./api.ts";
  import Player from "./Player.svelte";
  import { t } from "./text.ts";
  import { dayValue, nearestRecorded, parseDay, startOfDay, type Range } from "./time.ts";
  import Timeline from "./Timeline.svelte";

  let { cameras, camera, time }: { cameras: Camera[]; camera?: string; time?: number } = $props();

  const HOUR = 3_600_000;

  const selected = $derived(cameras.find((c) => c.name === camera) ?? cameras[0]);
  const name = $derived(selected?.name ?? "");
  // svelte-ignore state_referenced_locally
  let day = $state(startOfDay(time ?? Date.now()));
  const end = $derived(startOfDay(day, 1));
  let ranges = $state<Range[]>([]);
  /** Where playback was asked to start. */
  let wanted = $state<number>();
  /** What is on the screen now. */
  let current = $state<number>();
  let gap = $state(false);
  /** The hour on the screen, for choosing a moment exactly. */
  const hour = $derived(
    current !== undefined && current >= day && current < end
      ? current - ((current - day) % HOUR)
      : undefined,
  );

  $effect(() => {
    if (time) {
      wanted = time;
      day = startOfDay(time);
    }
  });

  $effect(() => {
    if (!name) return;
    const [camera, from, to] = [name, day, end];
    let active = true;
    ranges = [];
    const load = async () => {
      const result = await getRanges(camera, from, to).catch(() => undefined);
      if (active && result) ranges = result;
    };
    void load();
    const timer = setInterval(load, 15_000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  });

  async function play(ms: number) {
    let start = nearestRecorded(ranges, ms);
    if (start === undefined && end > Date.now()) {
      // Something newer may have been recorded since the last look.
      const camera = name;
      const fresh = await getRanges(camera, day, end).catch(() => undefined);
      if (!fresh || camera !== name) return;
      ranges = fresh;
      start = nearestRecorded(fresh, ms);
    }
    gap = start === undefined;
    if (start === undefined) return;
    current = start;
    location.hash = `recordings/${name}/${Math.floor(start)}`;
    wanted = Math.floor(start);
  }

  function choose(event: Event & { currentTarget: HTMLSelectElement }) {
    const at = current ?? wanted;
    location.hash = `recordings/${event.currentTarget.value}${at ? `/${Math.floor(at)}` : ""}`;
  }

  function go(to: number | undefined) {
    if (to === undefined) return;
    day = to;
    gap = false;
  }
</script>

<div class="controls">
  <label>
    {t.camera}
    <select value={name} onchange={choose}>
      {#each cameras as c (c.name)}<option value={c.name}>{c.title}</option>{/each}
    </select>
  </label>
  <button onclick={() => go(startOfDay(day, -1))} aria-label={t.previousDay}>‹</button>
  <label>
    {t.day}
    <input
      type="date"
      value={dayValue(day)}
      max={dayValue(Date.now())}
      onchange={(e) => go(parseDay(e.currentTarget.value))}
    />
  </label>
  <button onclick={() => go(startOfDay(day, 1))} disabled={end > Date.now()} aria-label={t.nextDay}>›</button>
</div>

<Timeline
  from={day}
  to={end}
  {ranges}
  {current}
  label={t.timeline}
  tick={HOUR}
  labelEvery={3}
  onpick={play}
/>
{#if hour !== undefined}
  <Timeline
    from={hour}
    to={hour + HOUR}
    {ranges}
    {current}
    label={t.timelineHour}
    tick={HOUR / 12}
    labelEvery={2}
    onpick={play}
  />
{/if}
{#if gap}<p role="status">{t.noVideo}</p>{/if}

{#if wanted !== undefined && name}
  <Player camera={name} start={wanted} ontime={(ms) => (current = ms)} onseek={play} />
{:else}
  <p>{t.choose}</p>
{/if}

<style>
  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 0.5rem;
    margin-bottom: 0.75rem;
  }
  label {
    display: grid;
    gap: 0.2rem;
    color: var(--quiet);
  }
  label > * {
    color: var(--text);
  }
  p {
    color: var(--quiet);
  }
</style>
