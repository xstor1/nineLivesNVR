<script lang="ts">
  /** When and where something happened on one day. */
  import { getActivity, type Overview, type Part } from "./api.ts";
  import Cat from "./Cat.svelte";
  import { choiceAddress, dateText, hoursText, type ObjectName, OBJECTS, parseDay, timeText } from "./events.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import { clock, HOUR, startOfDay } from "./time.ts";

  interface Props {
    overview: Overview;
    /** The part of the address after the question mark. */
    address: string;
    onlogout?: () => void;
  }
  let { overview, address, onlogout }: Props = $props();

  const values = $derived(new URLSearchParams(address));
  const today = $derived(startOfDay(time.now));
  const day = $derived(parseDay(values.get("day") ?? "") ?? today);
  const object = $derived(Object.keys(OBJECTS).find((o) => o === values.get("object")) as ObjectName | undefined);
  const end = $derived(startOfDay(day, 1));
  /** 23 or 25 on days with a clock change. */
  const hours = $derived(Array.from({ length: Math.round((end - day) / HOUR) }, (_, i) => day + i * HOUR));

  let parts = $state.raw<Part[]>();
  let loaded = $state("");
  let failed = $state(false);
  const wanted = $derived(`${day} ${object ?? ""}`);
  $effect(() => {
    const [from, to, key, query] = [day, end, wanted, object ? `object=${object}` : ""];
    let active = true;
    const load = async () => {
      const found = await getActivity(query, from, to, HOUR).catch(() => undefined);
      if (!active) return;
      failed = !found;
      if (!found) return;
      parts = found;
      loaded = key;
    };
    void load();
    const timer = setInterval(() => to > time.now && !document.hidden && load(), 15_000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  });

  const counts = $derived(new Map(parts?.map((p) => [`${p.camera} ${p.part}`, p.count])));
  const most = $derived(Math.max(1, ...(parts ?? []).map((p) => p.count)));
  const rows = $derived(
    overview.cameras
      .filter((c) => c.detect)
      .map((c) => {
        const cells = hours.map((_, i) => counts.get(`${c.name} ${i}`) ?? 0);
        return { camera: c, cells, sum: cells.reduce((a, b) => a + b, 0) };
      }),
  );
  const total = $derived(rows.reduce((sum, r) => sum + r.sum, 0));
  const title = $derived(timeText({ objects: [], cameras: [], day }, time.now));
  /** Small numbers have to differ, too, so not in proportion. */
  const shade = (n: number) => (n ? Math.round(18 + 72 * Math.sqrt(n / most)) : 0);
  const minutes = (ms: number) => new Date(ms).getHours() * 60;
  /** In autumn one hour comes twice, and a filter cannot tell them apart. */
  const until = (from: number) => (minutes(from + HOUR) === minutes(from) ? minutes(from) + 60 : minutes(from + HOUR));
  const events = (camera: string, from?: number) =>
    `#events${choiceAddress({
      objects: object ? [object] : [],
      cameras: [camera],
      day,
      hours: from === undefined ? undefined : [minutes(from), until(from)],
    })}`;
  const many = (n: number) => (n === 1 ? "1 event" : `${n} events`);

  function choose(day: number, wanted = object) {
    const text = new URLSearchParams({ day: dateText(day), ...(wanted ? { object: wanted } : {}) });
    location.replace(`#activity?${text}`);
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("input, select, dialog"))) {
      location.hash = "events";
    }
  }}
/>

<Header title="Activity" {onlogout}>
  {#snippet lead()}
    <a class="button icon" href="#events" aria-label="Back to events" title="Back to events"><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}{title}{loaded === wanted ? `, ${many(total)}` : ""}{/snippet}
</Header>

<div class="filters">
  <button class="button icon" type="button" aria-label="Day before" title="Day before" onclick={() => choose(startOfDay(day, -1))}>
    <Icon name="back" />
  </button>
  <input
    class="button"
    type="date"
    aria-label="Day"
    max={dateText(today)}
    value={dateText(day)}
    onchange={(e) => {
      const chosen = parseDay(e.currentTarget.value);
      if (chosen !== undefined) choose(chosen);
    }}
  />
  <button
    class="button icon"
    type="button"
    aria-label="Day after"
    title="Day after"
    disabled={day >= today}
    onclick={() => choose(end)}><Icon name="next" /></button
  >
  <select
    class="button"
    aria-label="What to count"
    value={object ?? ""}
    onchange={(e) => choose(day, (e.currentTarget.value || undefined) as ObjectName | undefined)}
  >
    <option value="">Everything</option>
    {#each Object.entries(OBJECTS) as [name, [, many]] (name)}<option value={name}>{many}</option>{/each}
  </select>
</div>

{#if loaded !== wanted}
  <p class="mute empty">{failed ? "The events cannot be read right now. Trying again." : "Loading…"}</p>
{:else if !total}
  <div class="empty">
    <Cat size={64} asleep />
    <h2>Nothing was noticed</h2>
    <p class="mute">Either it was quiet, or the detection was not running.</p>
  </div>
{:else}
  <section class="card">
    <table>
      <caption class="hidden">Number of events by camera and hour</caption>
      <thead>
        <tr>
          <th scope="col"><span class="hidden">Camera</span></th>
          {#each hours as h, i (h)}
            <th class={["small mute digits", i % 3 && "spare"]} scope="col"><span>{clock(h, false).slice(0, 2)}</span></th>
          {/each}
          <th class="small mute" scope="col">Day</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as { camera, cells, sum } (camera.name)}
          <tr>
            <th scope="row"><a href={events(camera.name)}>{camera.title}</a></th>
            {#each cells as n, i (i)}
              {const h = $derived(hours[i] ?? day)}
              <td>
                {#if n}
                  <a
                    class="cell"
                    href={events(camera.name, h)}
                    style:--shade="{shade(n)}%"
                    aria-label="{camera.title}, {clock(h, false)}: {many(n)}"
                    ><span class="tip small">{many(n)}, {clock(h, false)}–{hoursText(minutes(h + HOUR))}</span></a
                  >
                {:else}
                  <span class={["cell", h > time.now && "future"]}><span class="hidden">0</span></span>
                {/if}
              </td>
            {/each}
            <td class="sum digits">{sum}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <p class="small mute">The stronger the shade, the more events began in that hour. Choose a field to see them. <span class="phone">The first row is the time before noon.</span></p>
  </section>
{/if}

<style>
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  section {
    display: grid;
    gap: 16px;
    padding: 18px 20px;
  }
  table {
    width: 100%;
    border-spacing: 2px;
    table-layout: fixed;
  }
  th {
    padding: 0;
    font-weight: 400;
  }
  thead th:first-child {
    width: 168px;
  }
  thead th:last-child {
    width: 52px;
    text-align: right;
  }
  thead span {
    display: block;
    width: 0;
    overflow: visible;
  }
  .spare span {
    visibility: hidden;
  }
  tbody th {
    padding-right: 12px;
    overflow: hidden;
    font-weight: 500;
    text-align: left;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  tbody th a:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  td {
    padding: 0;
  }
  .cell {
    position: relative;
    display: block;
    height: 32px;
    border-radius: 4px;
    background: var(--fill);
  }
  a.cell {
    background: color-mix(in srgb, var(--ink) var(--shade), var(--fill));
  }
  a.cell:hover {
    outline: 2px solid var(--ink);
    outline-offset: 1px;
  }
  .future {
    background: none;
  }
  .tip {
    position: absolute;
    bottom: calc(100% + 8px);
    left: 50%;
    z-index: 2;
    display: none;
    padding: 4px 8px;
    border-radius: 6px;
    background: var(--ink);
    color: var(--on);
    white-space: nowrap;
    transform: translateX(-50%);
    pointer-events: none;
  }
  .cell:hover .tip,
  .cell:focus-visible .tip {
    display: block;
  }
  .sum {
    font-weight: 500;
    text-align: right;
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: 10px;
    padding: 72px 16px;
    text-align: center;
    --behind: var(--bg);
  }
  .phone {
    display: none;
  }
  @media (max-width: 760px) {
    .phone {
      display: inline;
    }
    section {
      padding: 12px;
    }
    /* The name gets a line of its own, so that a finger can hit an hour. */
    table,
    thead,
    tbody {
      display: block;
    }
    tr {
      display: grid;
      grid-template-columns: repeat(12, minmax(0, 1fr));
      gap: 3px;
      margin-bottom: 14px;
    }
    thead {
      display: none;
    }
    tbody th {
      grid-area: 1 / 1 / 2 / 11;
    }
    .sum {
      grid-area: 1 / 11 / 2 / 13;
    }
    .cell {
      height: 28px;
    }
    .tip {
      display: none !important;
    }
  }
</style>
