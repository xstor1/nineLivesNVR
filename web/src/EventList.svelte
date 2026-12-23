<script lang="ts">
  import { untrack } from "svelte";
  import { type Found, getEvents, markSeen, type Overview, type Page, thumbnailUrl } from "./api.ts";
  import Cat from "./Cat.svelte";
  import {
    byDay,
    type Choice,
    choiceAddress,
    choiceQuery,
    detectionTrouble,
    FITS,
    hasRecording,
    isEmpty,
    isDoubtful,
    isGoingOn,
    LEAD,
    length,
    merge,
    namesOf,
    OBJECTS,
    platesIn,
    update,
    type Visit,
    visits,
  } from "./events.ts";
  import Filters from "./Filters.svelte";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { keepList, keptList } from "./listed.svelte.ts";
  import { time } from "./now.svelte.ts";
  import { clock, moment } from "./time.ts";

  interface Props {
    overview: Overview;
    choice: Choice;
    onseen: () => void;
  }
  let { overview, choice, onseen }: Props = $props();

  /** Up to here everything has been seen. */
  const seen = $derived(overview.new?.until_ms ?? Infinity);
  const unseen = $derived(overview.new?.count ?? 0);
  async function allSeen() {
    await markSeen(now).catch(() => {});
    onseen();
  }

  /** Described events are few or many; the newest are enough to see which it is. */
  const DESCRIBED = 12;

  const now = $derived(time.now);
  // As text, so that a new but equal choice does not load everything again.
  const query = $derived(choiceQuery(choice, now));
  /** The most similar first instead of the newest. */
  const searching = $derived(choice.text !== undefined);
  const impossible = $derived(isEmpty(choice, now));
  const filtered = $derived(choiceAddress(choice) !== "");

  const kept = untrack(() => keptList(query));
  let events = $state.raw<Found[]>(kept?.events ?? []);
  /** Found since the list was shown. */
  let waiting = $state.raw<Found[]>([]);
  /** Set if there are so many new events that some between them and the list are unknown. */
  let fresh = $state.raw<Page>();
  let next = $state<string | null>(kept?.next ?? null);
  let loaded = $state<string | undefined>(kept?.query);
  let failed = $state(false);
  let busy = $state(false);
  /** The words are in the description. */
  let described = $state.raw<Found[]>(kept?.described ?? []);
  let apart = $state.raw<ReadonlySet<number>>(kept?.apart ?? new Set());

  const cameras = $derived(new Map(overview.cameras.map((c) => [c.name, c])));
  const alone = (e: Found): Visit => ({ events: [e], best: e });
  const groups = $derived(
    searching
      ? [
          { title: "Described like this", visits: described.map(alone) },
          { title: "Looks like this", visits: events.map(alone) },
        ].filter((g) => g.visits.length)
      : byDay(events, now).map((d) => ({ title: d.title, visits: visits(d.events, apart) })),
  );
  const trouble = $derived(detectionTrouble(overview, now));
  /** The descriptions could not be searched so far. */
  let wordless = $state(false);
  const vague = $derived(searching && !wordless && !described.length && (events[0]?.likeness ?? 1) < FITS);
  const unsearched = $derived(overview.analyzer?.search_waiting ?? 0);

  $effect(() => {
    const wanted = query;
    const once = searching;
    const text = choice.text;
    const nothing = impossible;
    let active = true;
    let loading = false;
    let pictures: Page | undefined;
    let words: Page | undefined;
    // An answer that changes while somebody looks through it only confuses.
    let done = untrack(() => once && loaded === wanted);
    const load = async () => {
      if (done) return;
      if (nothing) {
        [events, described, waiting, fresh, next, loaded, failed] = [[], [], [], undefined, null, wanted, false];
        return;
      }
      // Searching may take longer than the time between two attempts.
      if (loading) return;
      loading = true;
      await ask();
      loading = false;
    };
    const ask = async () => {
      const values = new URLSearchParams(wanted);
      values.delete("text");
      const [page, found] = await Promise.all([
        pictures ?? getEvents(wanted).catch(() => undefined),
        once && !words
          ? getEvents(values.toString(), { words: text, limit: DESCRIBED }).catch(() => undefined)
          : words,
      ]);
      words = found;
      if (!active) return;
      failed = !page;
      if (once) {
        pictures = page;
        done = page !== undefined && words !== undefined;
        wordless = !words;
      }
      if (!page) return;
      if (once && loaded === wanted) {
        // Only the descriptions were missing.
        described = words?.events ?? [];
        return;
      }
      if (!once && loaded === wanted && events.length) {
        const result = update(events, page);
        ({ shown: events, waiting } = result);
        fresh = result.hole ? page : undefined;
      } else {
        next = page.next;
        waiting = [];
        fresh = undefined;
        events = page.events;
        described = words?.events ?? [];
      }
      loaded = wanted;
    };
    void load();
    const timer = setInterval(() => !document.hidden && load(), 5000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  });

  // Only a video leads back to the same place; from elsewhere the list starts anew.
  $effect(() => () => {
    keepList(
      location.hash.startsWith("#camera") && loaded === query ? { query, events, next, described, apart } : undefined,
    );
  });

  async function older() {
    if (busy || !next) return;
    busy = true;
    const wanted = query;
    const page = await getEvents(wanted, { before: next }).catch(() => undefined);
    busy = false;
    if (!page || wanted !== query) return;
    events = merge(events, page.events);
    next = page.next;
  }

  function showNew() {
    if (fresh) ({ events, next } = fresh);
    else events = merge(events, waiting);
    waiting = [];
    fresh = undefined;
    window.scrollTo({ top: 0 });
  }

  /** Loads more when the end of the list comes near. */
  function reaching(node: HTMLElement) {
    let near = false;
    const load = async () => {
      // Many events may become one card, and then the end stays where it is. It is not worth loading everything.
      for (let i = 0; i < 5 && near && next; i++) {
        await older();
        await new Promise(requestAnimationFrame);
      }
    };
    const observer = new IntersectionObserver(
      (e) => {
        near = e.at(-1)?.isIntersecting ?? false;
        void load();
      },
      { rootMargin: "600px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }

  function search(e: SubmitEvent) {
    e.preventDefault();
    const field = new FormData(e.currentTarget as HTMLFormElement).get("text");
    question(String(field ?? "").trim() || undefined);
  }
  const question = (text: string | undefined) => location.replace(`#events${choiceAddress({ ...choice, text })}`);

  /** The rest of the address tells the video which events come before and after. */
  const link = (e: Found) =>
    `#camera/${e.camera}/${Math.max(e.start_ms - LEAD, 0)}?event=${e.id}&${choiceAddress(choice).slice(1) || "all=1"}`;
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    if (!(e.target instanceof HTMLElement && e.target.closest("input, select, dialog"))) location.hash = "";
  }}
/>

{#snippet content(visit: Visit)}
  {const { events, best } = $derived(visit)}
  {const plates = $derived(platesIn(visit))}
  {const first = $derived(events.at(-1) ?? best)}
  {const last = $derived(events[0] ?? best)}
  <span class="picture">
    <img src={thumbnailUrl(best)} alt="" loading="lazy" onerror={(i) => ((i.currentTarget as HTMLElement).style.visibility = "hidden")} />
  </span>
  <span class={["text", searching && "long"]}>
    <b>{namesOf(visit)}{#if last.start_ms > seen}<span class="dot" title="New"><span class="hidden">, new</span></span>{/if}</b>
    <span class="time digits"
      >{searching ? moment(best.start_ms, now) : clock(first.start_ms, events.length < 2)}{events.length > 1
        ? `–${clock(last.last_ms, false)}`
        : ""}</span
    >
    <span class="small mute place">{cameras.get(best.camera)?.title ?? best.camera}{best.zones.length ? `, ${best.zones.join(", ")}` : ""}</span>
    <span class="small mute">{isGoingOn(last, now) ? "Still there" : events.length > 1 ? "" : length(best.last_ms - best.start_ms)}</span>
    {#if plates}<span class="small digits plate">{plates}</span>{/if}
    {#if best.description}
      <span class="small about" title={best.description.text}>{#if isDoubtful(best)}<i>Probably not a {OBJECTS[best.object][0].toLowerCase()}.</i>{" "}{/if}{best.description.text}</span>
    {/if}
  </span>
{/snippet}

<Header title="Events">
  {#snippet detail()}{searching
      ? "Closest to the description first"
      : filtered ? "Filtered, newest first" : "Newest first"}{unseen ? `, ${unseen > 99 ? "more than 99" : unseen} new` : ""}{/snippet}
</Header>

{#if trouble}<p class="card trouble">{trouble}</p>{/if}

{#if overview.analyzer?.search || searching}
  <form class="search" role="search" onsubmit={search}>
    <Icon name="search" size={18} />
    <input
      type="search"
      name="text"
      maxlength="300"
      aria-label="Describe what to look for"
      placeholder="Try “man with a red bag”"
      autocomplete="off"
      enterkeyhint="search"
      value={choice.text ?? ""}
      oninput={(e) => {
        if (!e.currentTarget.value && searching) question(undefined);
      }}
    />
    <button class="button main" type="submit">Search</button>
  </form>
{/if}

<Filters {overview} {choice} />

{#if unseen && !searching}
  <button class="button seen" type="button" onclick={allSeen}>Mark all as seen</button>
{/if}

{#if loaded !== query && !failed}
  <p class="mute empty">{searching ? "Searching…" : "Loading…"}</p>
{:else if failed && (loaded !== query || !events.length)}
  <p class="mute empty">
    {searching
      ? "Searching does not work right now. Trying again."
      : overview.analyzer?.seen_ms ? "The list cannot be read right now. Trying again." : "Detection has not been started yet."}
  </p>
{:else if !groups.length}
  <div class="empty">
    <Cat size={64} asleep />
    <h2>{filtered ? "Nothing like that" : "Nothing yet"}</h2>
    <p class="mute">
      {filtered
        ? "No event matches this choice. It also finds nothing from times when the detection was not running."
        : "People, vehicles and animals will show up here once a camera sees them."}
    </p>
  </div>
{:else}
  {#if waiting.length}
    <button class="button main new" type="button" onclick={showNew}>
      Show {waiting.length}{fresh ? "+" : ""} new
    </button>
  {/if}
  {#if vague}
    <p class="card trouble">Nothing seems to fit well. These are the closest pictures.</p>
  {/if}
  {#if searching && wordless}
    <p class="card trouble">The descriptions cannot be searched right now. Trying again.</p>
  {/if}
  {#if searching && unsearched > 20}
    <p class="card trouble">{unsearched} new pictures cannot be found yet. The computer is still looking at them.</p>
  {/if}
  {#if choice.sure}
    <p class="small mute">Events the language model has not looked at yet are still shown.</p>
  {/if}
  {#each groups as group (group.title)}
    <section>
      <h2>{group.title}</h2>
      <div class="grid">
        {#each group.visits as visit (visit.best.id)}
          {const first = $derived(visit.events.at(-1) ?? visit.best)}
          <div class="card event">
            {#if hasRecording(first, cameras.get(first.camera)?.oldest_ms)}
              <a href={link(first)} title="Play the recording">{@render content(visit)}</a>
            {:else}
              {@render content(visit)}
              <span class="small mute gone">
                {cameras.has(first.camera) ? "The recording has been deleted" : "This camera has been removed"}
              </span>
            {/if}
            {#if visit.events.length > 1}
              <button
                class="count small"
                type="button"
                title="Show them one by one"
                onclick={() => (apart = new Set([...apart, ...visit.events.map((e) => e.id)]))}
                >{visit.events.length} times</button
              >
            {/if}
          </div>
        {/each}
      </div>
    </section>
  {/each}
  {#if searching && events.length}
    <p class="small mute end">These are the {events.length} most similar pictures. Filters narrow the search.</p>
  {/if}
  {#if next}
    <button class="button more" type="button" disabled={busy} onclick={older} {@attach reaching}>Show older</button>
  {/if}
{/if}

<style>
  .trouble {
    padding: 12px 16px;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 4px 4px 14px;
    border: 1px solid var(--line);
    border-radius: 16px;
    background: var(--card);
    color: var(--mute);
  }
  .search:focus-within {
    border-color: var(--ink);
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--ink);
    font: inherit;
  }
  .search input::placeholder {
    color: var(--mute);
    opacity: 1;
  }
  section {
    display: grid;
    gap: 12px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
    gap: 14px;
  }
  .event {
    position: relative;
    min-width: 0;
    overflow: hidden;
  }
  .event > a {
    display: block;
  }
  .event:has(> a:hover) {
    border-color: var(--edge);
  }
  .count {
    position: absolute;
    top: 8px;
    right: 8px;
    height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    background: rgb(17 17 19 / 0.78);
    color: #f2f2f3;
    font-weight: 500;
    cursor: pointer;
  }
  .gone {
    display: block;
    padding: 0 14px 12px;
  }
  .end {
    text-align: center;
  }
  .picture {
    display: block;
    aspect-ratio: 4 / 3;
    background: var(--fill);
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .text {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 2px 10px;
    padding: 11px 14px 12px;
    line-height: 20px;
  }
  .text b {
    font-weight: 500;
  }
  .place {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .text > :nth-child(even) {
    text-align: right;
  }
  .text > .about {
    grid-column: 1 / -1;
    display: -webkit-box;
    margin-top: 6px;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
  }
  .text > .plate {
    grid-column: 1 / -1;
    text-align: left;
    letter-spacing: 0.04em;
  }
  .about i {
    color: var(--mute);
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: 10px;
    padding: 72px 16px;
    text-align: center;
    --behind: var(--bg);
  }
  .new {
    position: sticky;
    top: 12px;
    z-index: 3;
    justify-self: center;
    margin-bottom: -64px;
    box-shadow: var(--shadow);
  }
  .more {
    justify-self: center;
  }
  .seen {
    justify-self: end;
  }
  .dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    margin: 0 0 2px 7px;
    border-radius: 50%;
    background: var(--ink);
  }
  @media (max-width: 760px) {
    .grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 10px;
    }
    .text {
      padding: 8px 11px 9px;
    }
  }
  /* A day does not fit beside the name, and on a phone hardly anything does. */
  @media (max-width: 760px) {
    .text > .time {
      grid-row: 3;
      grid-column: 1 / -1;
      font-size: 13px;
      line-height: 18px;
      text-align: left;
    }
    .text > :nth-child(4) {
      grid-row: 1;
      grid-column: 2;
      line-height: 20px;
    }
    .text > .place {
      grid-column: 1 / -1;
    }
  }
  .text.long > .time {
    grid-row: 3;
    grid-column: 1 / -1;
    font-size: 13px;
    line-height: 18px;
    text-align: left;
  }
  .text.long > :nth-child(4) {
    grid-row: 1;
    grid-column: 2;
    line-height: 20px;
  }
  .text.long > .place {
    grid-column: 1 / -1;
  }
</style>
