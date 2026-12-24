<script lang="ts">
  /** When packets got lost in the last day, one row for each camera, so that common times stand out. */
  import { getLosses, type Losses } from "./api.ts";
  import { advice, count } from "./system.ts";
  import { clock } from "./time.ts";

  let losses = $state.raw<Losses>();
  $effect(() => {
    let active = true;
    const load = async () => {
      const found = await getLosses().catch(() => undefined);
      if (active && found) losses = found;
    };
    void load();
    const timer = setInterval(() => !document.hidden && load(), 60_000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  });

  const rows = $derived(
    (losses?.cameras ?? []).map((c) => ({ ...c, sum: c.lost.reduce((a, b) => a + b, 0) })).filter((c) => c.sum),
  );
  const most = $derived(Math.max(1, ...rows.flatMap((r) => r.lost)));
  /** From a handful to hundreds of thousands, so by how many digits they have. */
  const shade = (n: number) => Math.round(25 + 75 * (Math.log(n + 1) / Math.log(most + 1)));
  const steps = $derived(losses ? Array.from({ length: losses.cameras[0]?.lost.length ?? 0 }, (_, i) => i) : []);
  const from = (i: number) => clock((losses?.from_ms ?? 0) + i * (losses?.step_ms ?? 0), false);
  /** Every four hours, on hours that can be divided by four. */
  const labelled = (i: number) => /^(00|04|08|12|16|20):00$/.test(from(i));
</script>

{#if losses?.cameras.length}
  <section class="card">
    <h2>Packets lost in the last 24 hours</h2>
    {#if !rows.length}
      <p class="mute">None. Everything that the cameras sent has arrived.</p>
    {:else}
      {#each advice(losses.cameras) as text (text)}<p class="advice">{text}</p>{/each}
      <div class="rows">
        {#each rows as row (row.name)}
          <a href="#camera/{row.name}">{row.title}</a>
          <span class="digits sum">{count(row.sum)}</span>
          <div class="strip" role="img" aria-label="{count(row.sum)} packets lost, in {row.lost.filter(Boolean).length} of {row.lost.length} half hours">
            {#each row.lost as n, i (i)}
              <span class={["cell", n && "lost"]} style:--shade={n ? `${shade(n)}%` : undefined}>
                {#if n}<span class={["tip small", i < 8 && "right", i >= steps.length - 8 && "left"]}>{count(n)}, {from(i)}–{from(i + 1)}</span>{/if}
              </span>
            {/each}
          </div>
        {/each}
        <div class="strip times small mute digits" aria-hidden="true">
          {#each steps as i (i)}<span>{#if labelled(i)}<span>{from(i)}</span>{/if}</span>{/each}
        </div>
      </div>
      <p class="small mute">Where packets are lost, the picture stands still or falls apart. The stronger the shade, the more were lost in that half hour.</p>
    {/if}
  </section>
{/if}

<style>
  section {
    padding: 20px 24px;
  }
  p {
    margin-top: 10px;
  }
  .rows {
    display: grid;
    grid-template-columns: minmax(0, max-content) minmax(0, 1fr) max-content;
    grid-auto-flow: dense;
    align-items: center;
    gap: 8px 16px;
    margin-top: 16px;
  }
  a {
    overflow: hidden;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  a:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .strip {
    display: grid;
    grid-column: 2;
    grid-auto-columns: minmax(0, 1fr);
    grid-auto-flow: column;
    gap: 2px;
  }
  .times {
    height: 18px;
  }
  .times > span {
    width: 0;
    white-space: nowrap;
  }
  .cell {
    position: relative;
    height: 28px;
    border-radius: 3px;
    background: var(--fill);
  }
  .lost {
    background: color-mix(in srgb, var(--ink) var(--shade), var(--fill));
  }
  .lost:hover {
    outline: 2px solid var(--ink);
    outline-offset: 1px;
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
  .tip.right {
    left: 0;
    transform: none;
  }
  .tip.left {
    right: 0;
    left: auto;
    transform: none;
  }
  .lost:hover .tip {
    display: block;
  }
  .sum {
    grid-column: 3;
    text-align: right;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
    /* The name gets a line of its own. */
    .rows {
      grid-template-columns: minmax(0, 1fr) max-content;
      gap: 4px 12px;
    }
    .strip {
      grid-column: 1 / -1;
      gap: 1px;
      margin-bottom: 8px;
    }
    .sum {
      grid-column: 2;
    }
    .cell {
      border-radius: 1px;
    }
  }
</style>
