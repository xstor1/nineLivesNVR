<script lang="ts">
  /** What happened while nobody looked, on the first page. */
  import { untrack } from "svelte";
  import { getEvents, markSeen, type Overview } from "./api.ts";
  import EventPicture from "./EventPicture.svelte";
  import { eventLink, hasRecording, namesOf, type Visit, visits } from "./events.ts";
  import { time } from "./now.svelte.ts";
  import { clock, moment } from "./time.ts";

  let { overview, onseen }: { overview: Overview; onseen: () => void } = $props();

  const MOST = 14;
  /** What was new when the page was opened. Later ones would move the cameras under a finger. */
  let list = $state.raw<Visit[]>();
  let count = $state(untrack(() => overview.new?.count ?? 0));
  let until = 0;
  const cameras = $derived(new Map(overview.cameras.map((c) => [c.name, c])));

  async function load() {
    const [news, now] = [overview.new, time.now];
    if (!news?.count) return void ([count, list] = [0, []]);
    const page = await getEvents("", { limit: 100 }).catch(() => undefined);
    if (!page) return void ([count, list] = [0, []]);
    until = now;
    list = visits(page.events.filter((e) => e.start_ms > news.until_ms && cameras.has(e.camera))).slice(0, MOST);
    count = news.count;
  }
  void untrack(load);

  async function seen() {
    [count, list] = [0, []];
    await markSeen(until).catch(() => {});
    onseen();
  }
</script>

<!-- Somebody comes back to a tab that was open all night. -->
<svelte:document onvisibilitychange={() => !document.hidden && load()} />

{#if count}
  <section aria-label="Since you looked last">
    <header>
      <h2>Since you looked last</h2>
      <span class="mute digits">{count > 99 ? "99+" : count} {count === 1 ? "event" : "events"}</span>
      <a class="small" href="#events">Show all</a>
      <button class="small" type="button" disabled={!list} onclick={seen}>Mark as seen</button>
    </header>
    <div class="row">
      {#each list ?? [] as visit (visit.best.id)}
        {const first = $derived(visit.events.at(-1) ?? visit.best)}
        {const last = $derived(visit.events[0] ?? visit.best)}
        {const recorded = $derived(hasRecording(first, cameras.get(first.camera)?.oldest_ms))}
        <a class="card" href={recorded ? eventLink(first) : "#events"}>
          <EventPicture event={visit.best} {recorded} now={time.now} />
          <span class="text">
            <b>{namesOf(visit)}</b>
            <span class="small mute">{cameras.get(first.camera)?.title}</span>
            <span class="small mute digits">{moment(first.start_ms, time.now)}{visit.events.length > 1 ? `–${clock(last.last_ms, false)}` : ""}</span>
          </span>
        </a>
      {:else}
        {#each { length: 8 } as _, i (i)}<div class="card ghost"></div>{/each}
      {/each}
    </div>
  </section>
{/if}

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 12px;
  }
  h2 {
    font-size: 17px;
  }
  header a {
    margin-left: auto;
  }
  header a,
  header button {
    padding: 6px 0;
    border: 0;
    background: none;
    font-weight: 500;
    text-decoration: underline;
    text-decoration-color: var(--edge);
    text-underline-offset: 3px;
    cursor: pointer;
  }
  .row {
    display: flex;
    gap: 12px;
    padding-bottom: 4px;
    overflow-x: auto;
    scrollbar-width: thin;
    scroll-snap-type: x proximity;
  }
  .card {
    flex: none;
    width: 164px;
    overflow: hidden;
    border-radius: 14px;
    scroll-snap-align: start;
  }
  a.card:hover {
    border-color: var(--edge);
  }
  .ghost {
    height: 197px;
  }
  .text {
    display: grid;
    padding: 8px 12px 10px;
  }
  .text > * {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  b {
    font-weight: 500;
    line-height: 20px;
  }
  @media (max-width: 760px) {
    /* The menu below has the same. */
    header a {
      display: none;
    }
    header button {
      margin-left: auto;
    }
    /* The row goes to the edges, so that one sees that it continues. */
    .row {
      margin: 0 -16px;
      padding: 0 16px 2px;
      scroll-padding: 16px;
      scrollbar-width: none;
    }
    .card {
      width: 138px;
    }
    .ghost {
      height: 178px;
    }
  }
</style>
