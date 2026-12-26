<script lang="ts">
  /** How busy the computer is that records. */
  import { getSystem, type Series, type System } from "./api.ts";
  import Chart from "./Chart.svelte";
  import { failing } from "./disk.ts";
  import Header from "./Header.svelte";
  import Losses from "./Losses.svelte";
  import Update from "./Update.svelte";
  import { bytes, ceiling, count, facts, megabits, percent, rate, skipped, speed, waiting } from "./system.ts";

  const WINDOWS = [
    [60, "1 hour"],
    [360, "6 hours"],
    [1440, "24 hours"],
  ] as const;
  const USES = { recordings: "recordings", data: "database", exports: "exports" };
  const nameOf = (uses: (keyof typeof USES)[]) => `Disk with ${new Intl.ListFormat("en-GB").format(uses.map((use) => USES[use]))}`;
  const PROCESSES = { record: "Recording", analyze: "Detection and search", api: "Web" };

  interface Props {
    /** The version that runs. */
    version: string | null;
    /** This person may change nothing. */
    watches: boolean;
  }
  let { version, watches }: Props = $props();

  let minutes = $state<number>(60);
  let system = $state.raw<System>();
  let failed = $state(false);
  let at = $state<number>();
  $effect(() => {
    let active = true;
    const wanted = minutes;
    const load = async () => {
      const found = await getSystem(wanted).catch(() => undefined);
      if (!active) return;
      failed = !found;
      system = found ?? system;
    };
    void load();
    const timer = setInterval(() => !document.hidden && load(), 5000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  });

  interface Tile {
    name: string;
    now: string;
    detail: string;
    values: Series;
    max: number;
    text: (value: number | null) => string;
  }
  const degrees = (value: number | null) => value !== null && `${Math.round(value)} °C`;
  const tiles = $derived.by((): Tile[] => {
    if (!system) return [];
    const { now, series, card, disks, memory_bytes } = system;
    const share = (name: string, value: number | null, values: Series, detail: string): Tile => ({
      name,
      now: percent(value),
      detail,
      values,
      max: 1,
      text: percent,
    });
    const memory = (name: string, value: number | null, values: Series, total: number): Tile => ({
      name,
      now: bytes(value),
      detail: total ? `of ${bytes(total)}` : "",
      values,
      max: total || ceiling(values, 1e9),
      text: bytes,
    });
    return [
      share("Processor", now.cpu, series.cpu, facts(`${system.processors} threads`, degrees(now.temperature))),
      memory("Memory", now.memory, series.memory, memory_bytes),
      ...(card
        ? [
            share(
              "Graphics card",
              now.gpu,
              series.gpu,
              facts(card.name.replace(/^NVIDIA (GeForce )?/, ""), degrees(now.gpu_temperature), card.watts !== null && `${Math.round(card.watts)} W`),
            ),
            memory("Graphics memory", now.gpu_memory, series.gpu_memory, card.memory_bytes ?? 0),
            share("Video decoder", now.decoder, series.decoder, "Part of the graphics card"),
          ]
        : []),
      ...disks.map((disk) =>
        share(
          nameOf(disk.uses),
          disk.now.busy,
          disk.series.busy,
          facts(`Writes ${speed(disk.now.write)}`, `reads ${speed(disk.now.read)}`, `${bytes(disk.free_bytes)} free of ${bytes(disk.total_bytes)}`),
        ),
      ),
      {
        name: "From cameras",
        now: megabits(now.network),
        detail: "Main streams that are recorded",
        values: series.network,
        max: ceiling(series.network, 1e7),
        text: megabits,
      },
    ];
  });
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("dialog"))) location.hash = "home";
  }}
/>

<Header title="System">
  {#snippet detail()}How busy the computer is{/snippet}
</Header>

{#if !watches}<Update {version} />{/if}
{#if !system}
  <p class="mute empty">{failed ? "This cannot be read right now. Trying again." : "Loading…"}</p>
{:else}
  <div class="choice" role="group" aria-label="Time shown">
    {#each WINDOWS as [length, name] (length)}
      <button type="button" aria-pressed={minutes === length} onclick={() => (minutes = length)}>{name}</button>
    {/each}
  </div>

  {#each system.disks as disk (disk.uses.join())}
    {#if disk.faults}
      <section class="card" role="alert">
        <h2 class="red">{nameOf(disk.uses)} may be failing</h2>
        <p class="small">{failing(disk.faults, Date.now())}</p>
      </section>
    {/if}
  {/each}

  <ul>
    {#each tiles as tile (tile.name)}
      <li class="card">
        <h2>{tile.name}</h2>
        <p class="now digits">{tile.now}</p>
        <p class="small mute">{tile.detail}</p>
        <Chart name={tile.name} values={tile.values} max={tile.max} from={system.from_ms} step={system.step_ms} text={tile.text} bind:at />
      </li>
    {/each}
  </ul>

  <section class="card">
    <h2>Parts of the recorder</h2>
    <table>
      <thead>
        <tr class="small mute">
          <th scope="col">Part</th>
          <th scope="col">Processor</th>
          <th scope="col">Memory</th>
        </tr>
      </thead>
      <tbody>
        {#each system.processes as p (p.name)}
          <tr>
            <th scope="row">{PROCESSES[p.name]}{#if !p.running}{" "}<span class="red">does not run</span>{/if}</th>
            <td class="digits">{percent(p.cpu)}</td>
            <td class="digits">{bytes(p.memory_bytes)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <p class="small mute">Live view and descriptions are programs of their own. They count only in the charts above.</p>
  </section>

  <section class="card">
    <h2>Cameras now</h2>
    <div class="wide">
      <table>
        <thead>
          <tr class="small mute">
            <th scope="col">Camera</th>
            <th scope="col">Pictures per second</th>
            <th scope="col" class="more">Speed</th>
            <th scope="col">Packets lost in the last hour</th>
            <th scope="col" class="more">Checked for motion per second</th>
            <th scope="col" class="more">Seen by the model per second</th>
            <th scope="col">Skipped</th>
          </tr>
        </thead>
        <tbody>
          {#each system.cameras as c (c.name)}
            <tr>
              <th scope="row"><a href="#camera/{c.name}">{c.title}</a></th>
              <td class="digits">{rate(c.fps)}</td>
              <td class="digits more">{megabits(c.bits_per_s)}</td>
              <td class={["digits", c.lost && "red"]}>{count(c.lost)}</td>
              <td class="digits more">{rate(c.watched_fps)}</td>
              <td class="digits more">{rate(c.model_fps)}</td>
              <td class="digits">{percent(skipped(c))}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <p class="small mute">Skipped are pictures that detection had no time for. Recording is not affected by it.</p>
    {#if system.buffer}
      <p class={["small", system.buffer.fullest < 0.5 ? "mute" : "red"]}>
        While the disk is busy, video waits in memory. {waiting(system.buffer, Date.now())}
      </p>
    {/if}
  </section>

  <Losses />
{/if}

<style>
  .choice {
    width: min(360px, 100%);
  }
  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(300px, 100%), 1fr));
    gap: 20px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-template-rows: auto auto 1fr auto;
    padding: 18px 20px 20px;
  }
  li h2 {
    font-size: 15px;
    font-weight: 500;
    line-height: 22px;
  }
  .now {
    font-size: 28px;
    font-weight: 600;
    line-height: 36px;
    letter-spacing: -0.02em;
  }
  li :global(.chart) {
    margin-top: 16px;
  }
  section {
    padding: 20px 24px;
  }
  section > p {
    margin-top: 10px;
  }
  .wide {
    overflow-x: auto;
  }
  table {
    width: 100%;
    margin-top: 8px;
    border-spacing: 0;
  }
  th,
  td {
    height: 44px;
    padding: 0 0 0 16px;
    border-bottom: 1px solid var(--line);
    font-weight: 400;
    text-align: right;
    white-space: nowrap;
  }
  thead th {
    height: 40px;
    white-space: normal;
  }
  th:first-child {
    padding-left: 0;
    text-align: left;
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
  .empty {
    padding: 72px 16px;
    text-align: center;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
    .more {
      display: none;
    }
    th,
    td {
      padding-left: 8px;
    }
    /* A part that does not run says so behind its name. */
    section > table tbody th {
      white-space: normal;
    }
  }
</style>
