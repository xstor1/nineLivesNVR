<script lang="ts">
  import { untrack } from "svelte";
  import { type Found, getEvent, getEvents, getSummary, HttpError, markSeen, type Overview, type Page, type Summary } from "./api.ts";
  import Cat from "./Cat.svelte";
  import {
    byDay,
    canSumUp,
    type Choice,
    choiceAddress,
    choiceQuery,
    dateText,
    detectionTrouble,
    eventLink,
    exemplify,
    FITS,
    hasRecording,
    isCompared,
    isEmpty,
    isDoubtful,
    isGoingOn,
    isRanked,
    length,
    merge,
    nameOf,
    namesOf,
    nearbyQuery,
    OBJECTS,
    platesIn,
    similarLink,
    update,
    type Visit,
    visits,
    fastest,
    speedText,
  } from "./events.ts";
  import EventPicture from "./EventPicture.svelte";
  import Filters from "./Filters.svelte";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { type Named, namedIn } from "./finder.ts";
  import { keepList, keptList } from "./listed.svelte.ts";
  import { time } from "./now.svelte.ts";
  import Mistakes from "./Mistakes.svelte";
  import { getKnown, type Person } from "./people.ts";
  import { spotFrom, spotPicture } from "./spot.ts";
  import { AT_ONCE, collect, MOST, table } from "./table.ts";
  import { clock, moment } from "./time.ts";
  import Trail from "./Trail.svelte";
  import Worth from "./Worth.svelte";

  interface Props {
    overview: Overview;
    choice: Choice;
    onseen: () => void;
    watches: boolean;
  }
  let { overview, choice, onseen, watches }: Props = $props();

  /** Up to here everything has been seen. */
  const seen = $derived(overview.new?.until_ms ?? Infinity);
  const unseen = $derived(overview.new?.count ?? 0);
  async function allSeen() {
    await markSeen(now).catch(() => {});
    onseen();
  }

  /** Described events are few or many; the newest are enough to see which it is. */
  const DESCRIBED = 12;
  /** One or two rows. */
  const NEAR = 8;

  const now = $derived(time.now);
  // As text, so that a new but equal choice does not load everything again.
  const query = $derived(choiceQuery(choice, now));
  /** The most similar first instead of the newest. */
  const searching = $derived(isRanked(choice));
  const kept = untrack(() => keptList(query));
  let events = $state.raw<Found[]>(kept?.events ?? []);
  /** Events are compared with examples. */
  const comparing = $derived(isCompared(choice));
  const examples = $derived(comparing ? (choice.like ?? []).join() : "");
  const others = $derived(comparing ? (choice.unlike ?? []).join() : "");
  const spot = $derived.by(() => {
    const place = comparing && choice.spot ? spotFrom(choice.spot) : undefined;
    return place && { ...place, url: spotPicture(choice.spot ?? "") };
  });
  /** What is known of the examples, which are not in the list. */
  let met = $state.raw<ReadonlyMap<number, Found>>(new Map());
  $effect(() => {
    const missing = examples.split(",").filter(Boolean).map(Number).filter((id) => !untrack(() => met).has(id));
    if (missing.length === 0) return;
    void Promise.all(missing.map((id) => getEvent(id).catch(() => undefined))).then((list) => {
      met = new Map([...met, ...list.flatMap((e) => (e ? [[e.id, e] as const] : []))]);
    });
  });
  const trail = $derived(
    examples.split(",").flatMap((id) => met.get(Number(id)) ?? []).toSorted((a, b) => a.start_ms - b.start_ms),
  );
  /** Nobody has looked at its picture yet, or never will. */
  let unknown = $state(false);

  /** Seen shortly before and after the examples: by far the most likely to be the same. */
  let nearby = $state.raw<Found[]>([]);
  // As text, for the same reason as above.
  const beside = $derived.by(() => {
    const seen = trail.map((e): [number, number] => [e.start_ms, e.last_ms]);
    if (spot) seen.push([spot.ms, spot.ms]);
    return comparing && seen.length ? nearbyQuery(choice, seen) : "";
  });
  $effect(() => {
    const wanted = beside;
    if (!wanted) return void (nearby = []);
    let active = true;
    getEvents(wanted, { limit: 60 }).then((page) => active && (nearby = page.events), () => {});
    return () => (active = false);
  });
  const answered = $derived(new Set([examples, others].join().split(",").filter(Boolean).map(Number)));
  /** A person is not looked for among cars. What was drawn is no object yet, but what looks most like it is one. */
  const kinds = $derived(new Set((trail.length ? trail : events.slice(0, 3)).map((e) => e.object)));
  /** The closest in time first, but shown in the order in which it happened. */
  const around = $derived.by(() => {
    const times = [...trail.map((e) => e.start_ms), ...(spot ? [spot.ms] : [])];
    const far = (e: Found) => Math.min(...times.map((t) => Math.abs(t - e.start_ms)));
    const open = nearby.filter((e) => !answered.has(e.id) && kinds.has(e.object));
    return open.toSorted((a, b) => far(a) - far(b)).slice(0, NEAR).toSorted((a, b) => a.start_ms - b.start_ms);
  });
  function answer(e: Found, fits?: boolean) {
    met = new Map([...met, [e.id, e]]);
    location.replace(`#events${choiceAddress(exemplify(choice, e.id, fits))}`);
  }
  const impossible = $derived(isEmpty(choice, now));
  const filtered = $derived(choiceAddress(choice) !== "");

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
          { title: "Just before and after", visits: around.map(alone) },
          {
            title: "Looks like this",
            visits: events.filter((e) => !comparing || (!answered.has(e.id) && !around.includes(e))).map(alone),
          },
        ].filter((g) => g.visits.length)
      : byDay(events, now).map((d) => ({ title: d.title, visits: visits(d.events, apart) })),
  );
  const trouble = $derived(detectionTrouble(overview, now));
  /** The descriptions could not be searched so far. */
  let wordless = $state(false);
  const vague = $derived(searching && !comparing && !wordless && !described.length && (events[0]?.likeness ?? 1) < FITS);
  const unsearched = $derived(overview.analyzer?.search_waiting ?? 0);

  $effect(() => {
    const wanted = query;
    const once = searching;
    const text = choice.text;
    unknown = false;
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
        pictures ??
          getEvents(wanted).catch((e: unknown) => {
            if (active) unknown = e instanceof HttpError && e.status === 409;
            return undefined;
          }),
        once && text === undefined
          ? { events: [], next: null }
          : once && !words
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

  let saving = $state(false);
  let saved = $state("");
  /** Everything that fits the filters, not only what is on the screen. */
  async function saveTable() {
    if (saving) return;
    [saving, saved] = [true, ""];
    try {
      const wanted = query;
      const all = await collect((before) => getEvents(wanted, { before, limit: AT_ONCE }));
      const titles = new Map(overview.cameras.map((c) => [c.name, c.title]));
      const text = table(all.events, titles, location.origin + location.pathname);
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([text], { type: "text/csv;charset=utf-8" }));
      link.download = `events-${dateText(now)}.csv`;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
      if (all.more) saved = `Only the latest ${MOST.toLocaleString("en")} events are in the table. Choose fewer days for the older ones.`;
    } catch {
      saved = "The table could not be made. Try again.";
    }
    saving = false;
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

  /** Only on request, because the model takes the graphics card for some seconds. `undefined` while it thinks. */
  let worth = $state.raw<{ query: string; summary?: Summary | "failed" }>();
  const summed = $derived(worth?.query === query ? worth : undefined);
  const summable = $derived(!!overview.analyzer?.describe && canSumUp(choice, now) && events.length > 2);
  async function sumUp() {
    const asked = query;
    worth = { query: asked };
    const summary = await getSummary(asked).catch(() => "failed" as const);
    if (worth?.query === asked) worth = { query: asked, summary };
  }

  function search(e: SubmitEvent) {
    e.preventDefault();
    const typed = String(new FormData(e.currentTarget as HTMLFormElement).get("text") ?? "").trim();
    const found = namedIn(typed, { people, cameras: overview.cameras, now });
    nobody = "";
    if (found && (seeing || !found.change.text)) {
      const base = without();
      const before = Object.fromEntries(Object.keys(found.change).map((key) => [key, base[key as keyof Choice]]));
      asked = { ...found, typed, before };
      show({ ...base, ...found.change });
    } else if (typed && !seeing) nobody = typed;
    else question(typed || undefined);
  }
  const show = (next: Choice) => location.replace(`#events${choiceAddress({ ...next, like: undefined, unlike: undefined, spot: undefined })}`);
  function question(text: string | undefined) {
    const base = without();
    [asked, nobody] = [undefined, ""];
    show({ ...base, text });
  }

  const seeing = $derived(overview.analyzer?.search ?? false);
  const named = $derived(Boolean(overview.analyzer?.faces || overview.analyzer?.pets));
  let people = $state.raw<Person[]>([]);
  $effect(() => {
    if (named) getKnown().then((k) => (people = k.people), () => {});
  });
  /** What was typed and understood as a name. It belongs to the field, so it goes when something else is typed. */
  let asked = $state.raw<Named & { typed: string; before: Partial<Choice> }>();
  const meant = $derived(asked && asked.change.person === choice.person && asked.change.text === choice.text ? asked : undefined);
  /** Typed where only names can be found. */
  let nobody = $state("");
  const without = (): Choice => (meant ? { ...choice, ...meant.before } : choice);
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
  {const fast = $derived(fastest(events))}
  <EventPicture event={best} recorded={hasRecording(best, cameras.get(best.camera)?.oldest_ms)} {now} />
  <span class={["text", searching && "long"]}>
    <b>{namesOf(visit)}{#if last.start_ms > seen}<span class="dot" title="New"><span class="hidden">, new</span></span>{/if}</b>
    <span class="time digits"
      >{searching ? moment(best.start_ms, now) : clock(first.start_ms, events.length < 2)}{events.length > 1
        ? `–${clock(last.last_ms, false)}`
        : ""}</span
    >
    <span class="small mute place">{cameras.get(best.camera)?.title ?? best.camera}{best.zones.length ? `, ${[...new Set(best.zones)].join(", ")}` : ""}{fast ? `, ${speedText(fast)}` : ""}</span>
    <span class="small mute">{isGoingOn(last, now) ? "Still there" : events.length > 1 ? "" : length(best.last_ms - best.start_ms)}</span>
    {#if plates}<span class="small digits plate">{plates}</span>{/if}
    {#if best.description}
      <span class="small about" title={best.description.text}>{#if isDoubtful(best)}<i>Probably not a {OBJECTS[best.object][0].toLowerCase()}.</i>{" "}{/if}{best.description.text}</span>
    {/if}
  </span>
{/snippet}

<Header title="Events">
  {#snippet detail()}{comparing
      ? "Most similar first"
      : searching
      ? "Closest to the description first"
      : filtered ? "Filtered, newest first" : "Newest first"}{unseen ? `, ${unseen > 99 ? "more than 99" : unseen} new` : ""}{/snippet}
  {#snippet actions()}
    {#if unseen && !searching}<button class="button" type="button" onclick={allSeen}>Mark all as seen</button>{/if}
    {#if events.length && !searching}
      <button
        class="button table"
        type="button"
        disabled={saving}
        aria-label="Save as table"
        title="All events that fit the filters, for a spreadsheet"
        onclick={saveTable}><Icon name="save" /><span>{saving ? "Saving…" : "Save as table"}</span></button
      >
    {/if}
  {/snippet}
</Header>
<p class={["mute", !saved && "hidden"]} role="status">{saved}</p>

{#if trouble}<p class="card trouble">{trouble}</p>{/if}

{#if seeing || searching || people.length}
  <form class="search" role="search" onsubmit={search}>
    <Icon name="search" size={18} />
    <input
      type="search"
      name="text"
      maxlength="300"
      aria-label={people.length ? (seeing ? "Name somebody or describe what to look for" : "Name somebody") : "Describe what to look for"}
      placeholder={people[0] ? (seeing ? `Try “${people[0].name}” or “man with a red bag”` : `Try “${people[0].name}”`) : "Try “man with a red bag”"}
      autocomplete="off"
      enterkeyhint="search"
      value={meant?.typed ?? choice.text ?? ""}
      oninput={(e) => {
        nobody = "";
        if (!e.currentTarget.value && (searching || meant)) question(undefined);
      }}
    />
    <button class="button main" type="submit">Search</button>
  </form>
  {#if nobody}
    <p class="small mute" role="status">Nobody has the name “{nobody}”.</p>
  {:else if meant}
    <p class="small mute" role="status">
      Events in which {meant.person.name} was recognised{meant.change.text ? `, closest to “${meant.change.text}” first` : ""}.
      {#if seeing}<button class="link" type="button" onclick={() => question(meant.typed)}>Search the pictures for “{meant.typed}” instead</button>{/if}
    </p>
  {/if}
{/if}

{#if comparing}
  <Trail
    events={trail}
    {spot}
    others={choice.unlike?.length ?? 0}
    {cameras}
    {now}
    link={(e) => eventLink(e, choice)}
    onremove={(id) => location.replace(`#events${choiceAddress(exemplify(choice, id))}`)}
    onforget={() => location.replace(`#events${choiceAddress({ ...choice, unlike: undefined })}`)}
    onclose={() => question(undefined)}
  />
{/if}

<Filters {overview} {choice} />

{#if overview.analyzer?.describe && !watches && !filtered && !searching}<Mistakes {cameras} />{/if}

{#if loaded !== query && !failed && !searching}
  <p class="hidden" role="status">Loading…</p>
  <div class="grid ghosts" aria-hidden="true">{#each { length: 12 } as _, i (i)}<div class="card ghost"></div>{/each}</div>
{:else if loaded !== query && !failed && !(comparing && groups.length)}
  <p class="mute empty">Searching…</p>
{:else if comparing && spot && !spot.url}
  <p class="mute empty">Only the browser in which it was drawn knows this picture. <a class="link" href="#camera/{spot.camera}/{spot.ms}">Draw around it again</a></p>
{:else if failed && (loaded !== query || !events.length)}
  <p class="mute empty">
    {unknown
      ? "This event cannot be compared yet. Its picture is still waiting to be looked at."
      : searching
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
  {#if summable && !summed}
    <button class="button worth" type="button" onclick={sumUp}>What was worth knowing?</button>
  {:else if summed}
    <section class="card worthy" aria-live="polite">
      <h2>Worth knowing</h2>
      {#if !summed.summary}
        <p class="mute">Reading the descriptions… Several days can take half a minute.</p>
      {:else if summed.summary === "failed"}
        <p class="mute">The language model does not answer right now. <button class="link" type="button" onclick={sumUp}>Try again</button></p>
      {:else if !summed.summary.highlights.length}
        <p class="mute">Too few events have a description to choose from.</p>
      {:else}
        <Worth summary={summed.summary.highlights} {cameras} {choice} />
        <p class="small mute">
          Chosen by the language model, which can overlook something.{summed.summary.left_out
            ? " There was more than it can read, so people and long visits came first."
            : ""}
        </p>
      {/if}
    </section>
  {/if}
  {#each groups as group (group.title)}
    <section>
      <h2>{group.title}</h2>
      <div class="grid">
        {#each group.visits as visit (visit.best.id)}
          {const first = $derived(visit.events.at(-1) ?? visit.best)}
          <div class="card event">
            {#if hasRecording(first, cameras.get(first.camera)?.oldest_ms)}
              <a href={eventLink(first, choice)} title="Play the recording">{@render content(visit)}</a>
            {:else}
              {@render content(visit)}
              <span class="small mute gone">
                {cameras.has(first.camera) ? "The recording has been deleted" : "This camera has been removed"}
              </span>
            {/if}
            {#if comparing}
              <div class="answers">
                <button class="button" type="button" onclick={() => answer(visit.best, true)}>Same</button>
                <button class="button" type="button" onclick={() => answer(visit.best, false)}>Different</button>
              </div>
            {:else if overview.analyzer?.search}
              <a class="like" href={similarLink(visit.best)} title="Events that look like this one" aria-label="Similar events"
                ><Icon name="similar" size={18} /></a
              >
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
  /* Only when it takes long enough to be noticed. */
  .ghosts {
    margin-top: 38px;
    animation: appear 0s 0.2s both;
  }
  .ghost {
    aspect-ratio: 1.02;
  }
  @keyframes appear {
    from {
      visibility: hidden;
    }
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
  .event > .like {
    position: absolute;
    top: 8px;
    left: 8px;
    display: grid;
    place-content: center;
    width: 32px;
    height: 32px;
    border-radius: 8px;
    background: rgb(17 17 19 / 0.78);
    color: #f2f2f3;
    opacity: 0;
  }
  .event:hover > .like,
  .like:focus-visible {
    opacity: 1;
  }
  /* Without a mouse nothing would show it. The event itself has the same button. */
  @media (hover: none) {
    .event > .like {
      display: none;
    }
  }
  .answers {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    padding: 0 12px 12px;
  }
  .answers .button {
    height: 38px;
    padding: 0 6px;
  }
  .gone {
    display: block;
    padding: 0 14px 12px;
  }
  .end {
    text-align: center;
  }
  .worth {
    justify-self: start;
  }
  .worthy {
    padding: 14px 16px;
    gap: 6px;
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
  @media (max-width: 760px) {
    .table span {
      display: none;
    }
  }
</style>
