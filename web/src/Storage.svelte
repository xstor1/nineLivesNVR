<script lang="ts">
  /** What the recordings take and how long the disk is enough. */
  import { getStorage, type Overview, type Storage } from "./api.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import { days, many, pace, room, size, unknown } from "./storage.ts";
  import { moment } from "./time.ts";

  let { overview }: { overview: Overview } = $props();

  let storage = $state.raw<Storage>();
  let failed = $state(false);
  $effect(() => {
    let active = true;
    const load = async () => {
      const found = await getStorage().catch(() => undefined);
      if (!active) return;
      failed = !found;
      storage = found ?? storage;
    };
    void load();
    const timer = setInterval(() => !document.hidden && load(), 60_000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  });

  const free = $derived(overview.recorder.free_bytes ?? 0);
  const used = $derived(storage?.cameras.reduce((sum, c) => sum + c.bytes, 0) ?? 0);
  const whole = $derived(storage ? room(storage, free) : 0);
  const left = $derived(storage && days(storage, free));
  const missing = $derived(storage ? unknown(overview.cameras.map((c) => c.name), storage) : []);
  /** That there is room for everything is only known if everything is known. */
  const enough = $derived(left === Infinity && missing.length ? undefined : left);
  const silent = $derived(overview.cameras.filter((c) => missing.includes(c.name)).map((c) => c.title));
  const most = $derived(Math.max(1, ...(storage?.cameras ?? []).map((c) => c.bytes)));
  const limits = $derived([...new Set(storage?.cameras.filter((c) => c.title !== null).map((c) => c.keep_days))]);
  const rows = $derived([...(storage?.cameras ?? [])].sort((a, b) => b.bytes - a.bytes));
  const events = $derived(storage?.cameras.some((c) => c.title !== null && c.keep_events_days));
  const explained = $derived.by(() => {
    if (enough === undefined) return "How long that is enough shows after an hour of recording on every camera.";
    if (enough !== Infinity) {
      return "Then the oldest recordings are overwritten." + (events ? " Those with events go last." : "") + " Judged by the last 24 hours." + (silent.length ? ` Without ${silent.join(", ")}, not recorded for long enough.` : "");
    }
    const [limit] = limits;
    return limits.length === 1 && limit
      ? `Recordings are deleted after ${many(limit)}, and there is room for all of them.`
      : "Every camera has its own limit of days, and there is room for all of them.";
  });
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("dialog"))) location.hash = "home";
  }}
/>

<Header title="Storage">
  {#snippet detail()}What the recordings take{/snippet}
</Header>

{#if !storage}
  <p class="mute empty">{failed ? "This cannot be read right now. Trying again." : "Loading…"}</p>
{:else}
  <section class="card sums">
    <dl>
      <div><dt class="mute">Recordings</dt><dd>{size(used)}</dd></div>
      <div><dt class="mute">Free space</dt><dd>{size(free)}</dd></div>
      <div>
        <dt class="mute">Enough for</dt>
        <dd>{enough === undefined ? "–" : enough === Infinity ? "Everything" : many(enough)}</dd>
      </div>
    </dl>
    <div class="bar" role="img" aria-label="{size(used)} of {size(whole)} used">
      <span style:width="{Math.min(100, (100 * used) / Math.max(1, whole))}%"></span>
    </div>
    <p class="small mute">{size(used)} of the {size(whole)} that recordings may take. {explained}
      <a class="link" href="#settings/recordings">Change how long recordings stay</a></p>
  </section>

  {#if rows.length}
    <section class="card">
      <table>
        <thead>
          <tr class="small mute">
            <th scope="col">Camera</th>
            <th class="bars" scope="col"><span class="hidden">Share</span></th>
            <th class="number" scope="col">Takes</th>
            <th class="number" scope="col">Per day</th>
            <th class="since" scope="col">Recorded since</th>
          </tr>
        </thead>
        <tbody>
          {#each rows as c (c.name)}
            {const daily = $derived(pace(c))}
            <tr>
              <th scope="row">
                {#if c.title}<a href="#camera/{c.name}">{c.title}</a>{:else}{c.name} <span class="small mute">(removed)</span>{/if}
              </th>
              <td class="bars"><span class="share" style:width="{(100 * c.bytes) / most}%"></span></td>
              <td class="number digits">{size(c.bytes)}</td>
              <td class="number digits">{daily === undefined ? "–" : size(daily)}</td>
              <td class="since">{moment(c.oldest_ms, time.now)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </section>
  {/if}
{/if}

<style>
  section {
    padding: 20px 24px;
  }
  .sums {
    display: grid;
    gap: 16px;
  }
  dl {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 16px;
    margin: 0;
  }
  dd {
    margin: 2px 0 0;
    font-size: 28px;
    font-weight: 600;
    line-height: 34px;
    letter-spacing: -0.02em;
  }
  dd::first-letter {
    text-transform: uppercase;
  }
  .bar {
    height: 10px;
    border-radius: 5px;
    background: var(--fill);
    overflow: hidden;
  }
  .bar span,
  .share {
    display: block;
    height: 100%;
    min-width: 2px;
    border-radius: 0 5px 5px 0;
    background: var(--ink);
  }
  .share {
    height: 10px;
    border-radius: 0 4px 4px 0;
    background: var(--rec);
  }
  table {
    width: 100%;
    border-spacing: 0;
  }
  th,
  td {
    height: 44px;
    padding: 0 16px 0 0;
    border-bottom: 1px solid var(--line);
    font-weight: 400;
    text-align: left;
  }
  thead th {
    height: 32px;
  }
  tbody tr:last-child > * {
    border-bottom: 0;
  }
  tbody th {
    font-weight: 500;
  }
  tbody a:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .bars {
    width: 34%;
  }
  .number {
    text-align: right;
    white-space: nowrap;
  }
  .since {
    width: 220px;
    padding: 0 0 0 16px;
  }
  .empty {
    padding: 72px 16px;
    text-align: center;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
    dd {
      font-size: 20px;
      line-height: 26px;
    }
    .bars,
    .since {
      display: none;
    }
    .number:nth-child(4) {
      padding-right: 0;
    }
  }
</style>
