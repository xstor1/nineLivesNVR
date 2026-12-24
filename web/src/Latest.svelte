<script lang="ts">
  /** What happened while nobody was at home, or while nobody looked, on the first page. */
  import { untrack } from "svelte";
  import { getEvents, getSummary, type Highlight, markSeen, type Overview } from "./api.ts";
  import EventPicture from "./EventPicture.svelte";
  import { choiceAddress, eventLink, hasRecording, isDoubtful, namesOf, type Visit, visits } from "./events.ts";
  import { alone, countText } from "./home.ts";
  import { time } from "./now.svelte.ts";
  import { clock, DAY, moment, type Range } from "./time.ts";

  let { overview, onseen }: { overview: Overview; onseen: () => void } = $props();

  const MOST = 14;
  /** What was new when the page was opened. Later ones would move the cameras under a finger. */
  let list = $state.raw<Visit[]>();
  let count = $state(untrack(() => overview.new?.count ?? 0));
  let until = 0;
  /** Without anybody at home, and what happened then in a few words. */
  let away = $state.raw<{ range: Range; over: boolean; text: string }>();
  /** Everybody comes home to the same events, so each browser keeps what it has shown. */
  const SEEN = "nvr.away-seen";
  function seenUntil(): number {
    try {
      return Number(localStorage.getItem(SEEN)) || 0;
    } catch {
      return 0;
    }
  }
  /** Comes some seconds later. Without it the pictures have to do. */
  let summary = $state.raw<Highlight[]>([]);
  /** Keeps the place, or the cameras would move under a finger. */
  let asking = $state(false);
  async function sumUp(range: Range) {
    if (!overview.analyzer?.describe) return;
    asking = true;
    const found = await getSummary(range).catch(() => []);
    if (until !== range[1]) return;
    [summary, asking] = [found.filter((h) => cameras.has(h.event.camera)), false];
  }
  const cameras = $derived(new Map(overview.cameras.map((c) => [c.name, c])));

  async function load() {
    const [news, now] = [overview.new, time.now];
    [summary, asking] = [[], false];
    const gone = alone(overview.mode, now, seenUntil());
    if (gone) {
      const page = await getEvents(`periods=${gone.range.map(Math.round).join("-")}`, { limit: 200 }).catch(() => undefined);
      const events = page?.events.filter((e) => cameras.has(e.camera) && !isDoubtful(e)) ?? [];
      if (events.length) {
        until = gone.range[1];
        [away, count] = [{ ...gone, text: `${countText(events)}${page?.next ? " and more" : ""}` }, events.length];
        void sumUp(gone.range);
        return void (list = visits(events).slice(0, MOST));
      }
    }
    away = undefined;
    if (!news?.count) return void ([count, list] = [0, []]);
    const page = await getEvents("", { limit: 100 }).catch(() => undefined);
    if (!page) return void ([count, list] = [0, []]);
    until = now;
    list = visits(page.events.filter((e) => e.start_ms > news.until_ms && cameras.has(e.camera))).slice(0, MOST);
    // Those of cameras that are gone cannot be shown.
    if (!list.length) return void (count = 0);
    count = news.count;
    // Longer ago than this it is too much for a few lines.
    if (now - news.until_ms < DAY) void sumUp([news.until_ms, now]);
  }
  void untrack(load);

  async function seen() {
    [count, list] = [0, []];
    if (away) {
      try {
        localStorage.setItem(SEEN, String(until));
      } catch {
        // It only comes again the next time.
      }
    }
    // Later ones may have been seen in the list already.
    await markSeen(Math.max(until, overview.new?.until_ms ?? 0)).catch(() => {});
    onseen();
  }
</script>

<!-- Somebody comes back to a tab that was open all night. -->
<svelte:document onvisibilitychange={() => !document.hidden && load()} />

{#if count}
  {const title = $derived(!away ? "Since you looked last" : away.over ? "While nobody was at home" : "While nobody is at home")}
  <section aria-label={title}>
    <header>
      <h2>{title}</h2>
      <span class="mute digits">
        {#if away}
          {moment(away.range[0], time.now)}{away.over ? `–${clock(away.range[1], false)}` : " until now"}: {away.text}
        {:else}{count > 99 ? "99+" : count} {count === 1 ? "event" : "events"}{/if}
      </span>
      <a class="small" href="#events{away ? choiceAddress({ objects: [], cameras: [], during: away.range }) : ''}">Show all</a>
      <button class="small" type="button" disabled={!list} onclick={seen}>Mark as seen</button>
    </header>
    {#if summary.length}
      <ul aria-label="Worth knowing, chosen by the language model">
        {#each summary as { text, event } (event.id)}
          {const recorded = $derived(hasRecording(event, cameras.get(event.camera)?.oldest_ms))}
          <li>
            <a href={recorded ? eventLink(event) : "#events"}>
              <span class="mute digits">{moment(event.start_ms, time.now)}</span>
              <b>{cameras.get(event.camera)?.title}</b>
              <span>{text}</span>
            </a>
          </li>
        {/each}
      </ul>
    {:else if asking}
      <p class="small mute">Looking for what was worth knowing…</p>
    {/if}
    <div class="row">
      {#if !list}
        {#each { length: 8 } as _, i (i)}<div class="card ghost"></div>{/each}
      {/if}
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
  ul {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li a {
    display: flex;
    flex-wrap: wrap;
    gap: 0 10px;
    padding: 6px 0;
  }
  li a:hover span:last-child {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  li .digits {
    min-width: 8em;
  }
  /* As high as four lines. */
  p {
    min-height: 146px;
    padding-top: 6px;
  }
  @media (max-width: 700px) {
    li .digits {
      min-width: 0;
    }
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
