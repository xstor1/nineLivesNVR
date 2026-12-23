<script lang="ts">
  import { untrack } from "svelte";
  /** What happened in a part of the picture: every motion with its picture, and when something came or went. */
  import { type Found, getEvents, getRanges, thumbnailUrl } from "./api.ts";
  import { type Change, findChanges } from "./changes.ts";
  import { LEAD, length, nameOf, OBJECTS } from "./events.ts";
  import { type Movement, movements, type Part, surroundings } from "./motion.ts";
  import { type Sight, sight } from "./sight.ts";
  import { clock, DAY, moment, type Range, SECOND } from "./time.ts";

  interface Props {
    camera: string;
    part: Part;
    /** What the time bar shows. */
    range: Range;
    at: number;
    now: number;
    /** Motion is known for this camera. */
    detected: boolean;
    motion?: Range[];
    onplay: (ms: number) => void;
  }
  let { camera, part, range, at, now, detected, motion, onplay }: Props = $props();

  const MOST = 60;
  // svelte-ignore state_referenced_locally
  let view = $state<"motion" | "changes">(detected ? "motion" : "changes");

  // Every motion.
  const wanted = $derived<Range>([Math.floor(range[0] / 60_000) * 60_000, Math.ceil(range[1] / 60_000) * 60_000]);
  const [from, to] = $derived(wanted);
  let events = $state.raw<Found[]>([]);
  $effect(() => {
    if (!detected) return;
    const [a, b] = [from, to];
    let active = true;
    const timer = setTimeout(async () => {
      const page = await getEvents(`camera=${camera}&from=${a}&to=${b}`, { limit: 300 }).catch(() => undefined);
      if (active && page) events = page.events;
    }, 200);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  });
  const all = $derived(movements((motion ?? []).filter(([a, b]) => b > range[0] && a < range[1]), events, part));
  const kinds = $derived([...new Set(all.flatMap((m) => (m.event ? [m.event.object] : [])))]);
  let kind = $state("");
  /** What was chosen may not be there any more while the time bar moves. */
  const only = $derived(kinds.length && (kind === "nothing" || kinds.some((k) => k === kind)) ? kind : "");
  const list = $derived(
    all.filter((m) => !only || (only === "nothing" ? !m.event : m.event?.object === only)),
  );
  const title = (m: Movement) => (m.event ? (m.here ? nameOf(m.event) : `${nameOf(m.event)} elsewhere`) : "Motion");
  /** Halfway through a short one something is more likely to be seen than at its beginning. */
  const middle = ([a, b]: Range) => a + Math.min((b - a) / 2, 5 * SECOND);

  // What came and went.
  const PERIODS = [
    ["bar", "On the time bar"],
    ["day", "24 hours before"],
    ["week", "7 days before"],
  ] as const;
  let period = $state<(typeof PERIODS)[number][0]>("day");
  let search = $state.raw<{ found: Change<Sight>[]; looked: number; shown: number; ms: number; done: boolean; failed?: boolean }>();
  let run = 0;
  async function start() {
    const id = ++run;
    const end = Math.min(period === "bar" ? range[1] : at, now);
    const begin = period === "bar" ? range[0] : end - (period === "day" ? DAY : 7 * DAY);
    const since = performance.now();
    const state = { found: [] as Change<Sight>[], looked: 0, shown: 0, ms: 0, done: false, failed: false };
    const show = (more: Partial<typeof state>) => {
      if (id !== run) return;
      search = Object.assign(state, more, { ms: performance.now() - since }) && { ...state };
    };
    show({});
    try {
      const recorded = await getRanges(camera, begin, end);
      const look = async (ms: number) => {
        if (id !== run) return undefined;
        const seen = await sight(camera, ms, part, () => id === run).catch(() => undefined);
        show({ looked: state.looked + 1, shown: state.shown + (seen ? 1 : 0) });
        return seen;
      };
      const found = await findChanges(look, recorded, [begin, end], period === "week" ? 64 : 32, (found) => show({ found }));
      show({ found, done: true });
    } catch {
      show({ done: true, failed: true });
    }
  }
  $effect(() => {
    void period;
    // It looks from the moment at which it was asked, and must not begin again while the recording plays on.
    if (view === "changes") untrack(() => void start());
  });
  $effect(() => () => void run++);
  const changes = $derived(search?.found.toReversed() ?? []);

  const around = $derived(surroundings(part));
  const box = $derived(
    `left:${((part.x - around.x) / around.w) * 100}%;top:${((part.y - around.y) / around.h) * 100}%;` +
      `width:${(part.w / around.w) * 100}%;height:${(part.h / around.h) * 100}%`,
  );
  let seen = $state<Record<number, string>>({});
  /** While time runs the list is made again and again, but each picture is asked for once. */
  const asked = new Set<number>();
  let open = true;
  $effect(() => () => void (open = false));
  /** Pictures are cut out only when somebody scrolls to them. */
  const picture = (ms: number) => (node: HTMLElement) => {
    const watch = new IntersectionObserver(
      ([entry]) => {
        if (!entry?.isIntersecting || asked.has(ms)) return;
        watch.disconnect();
        asked.add(ms);
        void sight(camera, ms, part, () => open)
          .then((s) => s && (seen[ms] = s.url))
          .catch(() => {});
      },
      { rootMargin: "100px" },
    );
    watch.observe(node);
    return () => watch.disconnect();
  };
</script>

<section class="card" aria-label="Results for this part">
  {#if detected}
    <div class="choice" role="group" aria-label="What to look for">
      <button type="button" aria-pressed={view === "motion"} onclick={() => (view = "motion")}>Motion</button>
      <button type="button" aria-pressed={view === "changes"} onclick={() => (view = "changes")}>Came or went</button>
    </div>
  {:else}
    <h2>Came or went</h2>
  {/if}

  {#if view === "motion"}
    {#if kinds.length}
      <select class="button" aria-label="Which motion" value={only} onchange={(e) => (kind = e.currentTarget.value)}>
        <option value="">All motion</option>
        {#each kinds as k (k)}<option value={k}>{OBJECTS[k][1]}</option>{/each}
        <option value="nothing">Nothing recognised</option>
      </select>
    {/if}
    <div class="list">
      {#each list.slice(0, MOST) as m (m.range[0])}
        <button class="item" type="button" onclick={() => onplay(Math.max(m.range[0], m.here && m.event ? m.event.start_ms : 0) - LEAD)}>
          {#if m.here && m.event}
            <span class="picture"><img src={thumbnailUrl(m.event)} alt="" loading="lazy" /></span>
          {:else}
            <span class="picture" {@attach picture(middle(m.range))}>
              {#if seen[middle(m.range)]}<img src={seen[middle(m.range)]} alt="" /><i style={box}></i>{/if}
            </span>
          {/if}
          <b>{title(m)}</b>
          <span class="small mute digits">{moment(m.range[0], now)}, {length(m.range[1] - m.range[0])}</span>
        </button>
      {:else}
        <p class="small mute">{motion ? "Nothing on the time bar. Choose a longer one, or move it." : "Searching…"}</p>
      {/each}
    </div>
    {#if list.length > MOST}<p class="small mute">The last {MOST} of {list.length}. A shorter time bar shows the others.</p>{/if}
  {:else}
    <select class="button" aria-label="How far back" bind:value={period}>
      {#each PERIODS as [value, title] (value)}<option {value}>{title}</option>{/each}
    </select>
    <p class="small mute" role="status">
      {#if !search?.done}Looking… {search?.looked ?? 0} pictures
      {:else if search.failed}The recordings cannot be read right now. <button class="link" type="button" onclick={start}>Try again</button>
      {:else if !search.looked}Nothing was recorded then.
      {:else if !search.shown}The pictures of this camera cannot be shown in this browser, so nobody knows.
      {:else if !changes.length && search.shown < 0.8 * search.looked}Nothing changed in {search.shown} pictures, but {search.looked - search.shown} others could not be read.
        <button class="link" type="button" onclick={start}>Try again</button>
      {:else if !changes.length}Nothing came or went for good. Who only walked by does not count.
      {:else}Found with {search.looked} pictures in {(search.ms / 1000).toFixed(1)} s{/if}
    </p>
    <div class="list">
      {#each changes as c (c.after.covers[0])}
        <button class="item" type="button" onclick={() => onplay(c.before.covers[0])}>
          <span class="pair">
            <span class="picture"><img src={c.before.url} alt="Before" /><i style={box}></i></span>
            <span class="picture"><img src={c.after.url} alt="After" /><i style={box}></i></span>
          </span>
          <b>Changed {moment(c.after.covers[0], now)}</b>
          <span class="small mute digits">Between {clock(c.before.covers[0])} and {clock(c.after.covers[0])}</span>
        </button>
      {/each}
    </div>
  {/if}
</section>

<style>
  section {
    display: grid;
    gap: 12px;
    min-width: 0;
    padding: 14px;
  }
  .list {
    display: grid;
    gap: 14px;
    max-height: calc(100dvh - 220px);
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  .item {
    display: grid;
    gap: 2px;
    min-width: 0;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }
  .picture {
    position: relative;
    display: block;
    aspect-ratio: 16 / 9;
    overflow: hidden;
    border-radius: 10px;
    background: var(--fill);
  }
  .item > :first-child {
    margin-bottom: 4px;
  }
  .item:hover b {
    text-decoration: underline;
  }
  .item b {
    font-weight: 500;
  }
  .pair {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  i {
    position: absolute;
    border: 1.5px solid #f2f2f3;
    border-radius: 3px;
    box-shadow: 0 0 0 1px rgb(17 17 19 / 0.5);
  }
  p {
    margin: 0;
  }
  @media (max-width: 1300px) {
    .list {
      grid-auto-flow: column;
      grid-auto-columns: 220px;
      max-height: none;
      overflow-x: auto;
      padding-bottom: 6px;
    }
    .list:has(.pair) {
      grid-auto-columns: 300px;
    }
  }
</style>
