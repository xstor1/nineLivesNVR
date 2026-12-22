<script lang="ts">
  import { type Found, getEvents, type Overview, thumbnailUrl } from "./api.ts";
  import Cat from "./Cat.svelte";
  import {
    byDay,
    type Choice,
    choiceAddress,
    choiceQuery,
    dateText,
    detectionTrouble,
    hasRecording,
    isDoubtful,
    isGoingOn,
    LEAD,
    length,
    merge,
    nameOf,
    type ObjectName,
    OBJECTS,
    parseChoice,
    update,
  } from "./events.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import { clock, moment } from "./time.ts";

  let { overview, choice, onlogout }: { overview: Overview; choice: Choice; onlogout?: () => void } = $props();

  const now = $derived(time.now);
  // As text, so that a new but equal choice does not load everything again.
  const query = $derived(choiceQuery(choice));
  let events = $state.raw<Found[]>([]);
  /** Found since the list was shown. */
  let waiting = $state.raw<Found[]>([]);
  let next = $state<string | null>(null);
  let loaded = $state("");
  let failed = $state(false);
  let busy = $state(false);

  const groups = $derived(
    choice.text !== undefined ? [{ start: 0, title: "Best matches", events }] : byDay(events, now),
  );
  const cameras = $derived(new Map(overview.cameras.map((c) => [c.name, c])));
  const zones = $derived([
    ...new Set(
      overview.cameras.filter((c) => !choice.camera || c.name === choice.camera).flatMap((c) => c.detect?.zones ?? []),
    ),
  ]);
  const trouble = $derived(detectionTrouble(overview, now));
  const filtered = $derived(query !== "");
  /** The most similar first instead of the newest. */
  const searching = $derived(choice.text !== undefined);
  const today = $derived(dateText(now));

  $effect(() => {
    const wanted = query;
    const once = searching;
    let active = true;
    const load = async () => {
      // An answer that changes while somebody looks through it only confuses.
      if (once && loaded === wanted) return;
      const page = await getEvents(wanted).catch(() => undefined);
      if (!active) return;
      failed = !page;
      if (!page) return;
      const oldest = page.events.at(-1);
      const known = events[0];
      // After a long sleep of the computer there may be a hole, so start again.
      const joined = !once && loaded === wanted && known && oldest && oldest.start_ms <= known.start_ms;
      if (joined) {
        ({ shown: events, waiting } = update(events, page.events));
      } else {
        next = page.next;
        waiting = [];
        events = page.events;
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
    events = merge(events, waiting);
    waiting = [];
    window.scrollTo({ top: 0 });
  }

  /** Loads more when the end of the list comes near. */
  function reaching(node: HTMLElement) {
    const observer = new IntersectionObserver((e) => e[0]?.isIntersecting && older(), { rootMargin: "600px" });
    observer.observe(node);
    return () => observer.disconnect();
  }

  const choose = (change: Partial<Choice>) =>
    location.replace(`#events${choiceAddress({ ...choice, ...change })}`);

  function toggle(name: ObjectName) {
    const on = choice.objects.includes(name);
    choose({ objects: on ? choice.objects.filter((o) => o !== name) : [...choice.objects, name] });
  }

  function search(e: SubmitEvent) {
    e.preventDefault();
    const field = new FormData(e.currentTarget as HTMLFormElement).get("text");
    choose({ text: String(field ?? "").trim() || undefined });
  }

  const zoneExists = (camera: string | undefined) =>
    overview.cameras.some((c) => (!camera || c.name === camera) && c.detect?.zones.includes(choice.zone ?? ""));
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("input, select, dialog"))) {
      location.hash = "";
    }
  }}
/>

{#snippet content(e: Found)}
  <span class="picture">
    <img src={thumbnailUrl(e)} alt="" loading="lazy" onerror={(i) => ((i.currentTarget as HTMLElement).style.visibility = "hidden")} />
  </span>
  <span class="text">
    <b>{nameOf(e)}</b>
    <span class="time digits">{searching ? moment(e.start_ms, now) : clock(e.start_ms)}</span>
    <span class="small mute place">{cameras.get(e.camera)?.title ?? e.camera}{e.zones.length ? `, ${e.zones.join(", ")}` : ""}</span>
    <span class="small mute">{isGoingOn(e, now) ? "Still there" : length(e.last_ms - e.start_ms)}</span>
    {#if e.description}
      <span class="small about" title={e.description.text}>{#if isDoubtful(e)}<i>Probably not a {OBJECTS[e.object][0].toLowerCase()}.</i>{" "}{/if}{e.description.text}</span>
    {/if}
  </span>
{/snippet}

<Header title="Events" {onlogout}>
  {#snippet lead()}
    <a class="button icon" href="#home" aria-label="Back to all cameras" title="Back to all cameras"><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}{searching
      ? "What fits the description, the best match first"
      : "Everything the cameras noticed, the newest first"}{/snippet}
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
      placeholder="Describe it, such as “man with a red backpack”"
      autocomplete="off"
      enterkeyhint="search"
      value={choice.text ?? ""}
      oninput={(e) => {
        if (!e.currentTarget.value && searching) choose({ text: undefined });
      }}
    />
    <button class="button main" type="submit">Search</button>
  </form>
{/if}

<div class="filters">
  <div class="objects" role="group" aria-label="What to show">
    {#each Object.entries(OBJECTS) as [name, [, many]] (name)}
      <button
        class={["button", choice.objects.includes(name as ObjectName) && "main"]}
        type="button"
        aria-pressed={choice.objects.includes(name as ObjectName)}
        onclick={() => toggle(name as ObjectName)}>{many}</button
      >
    {/each}
  </div>
  <div class="rest">
    <select
      class="button"
      aria-label="Camera"
      value={choice.camera ?? ""}
      onchange={(e) => {
        const camera = e.currentTarget.value || undefined;
        choose({ camera, zone: zoneExists(camera) ? choice.zone : undefined });
      }}
    >
      <option value="">All cameras</option>
      {#each overview.cameras as c (c.name)}<option value={c.name}>{c.title}</option>{/each}
    </select>
    {#if zones.length}
      <select
        class="button"
        aria-label="Zone"
        value={choice.zone ?? ""}
        onchange={(e) => choose({ zone: e.currentTarget.value || undefined })}
      >
        <option value="">Whole picture</option>
        {#each zones as zone (zone)}<option value={zone}>{zone}</option>{/each}
      </select>
    {/if}
    <input
      class="button"
      type="date"
      aria-label="Day"
      max={today}
      value={choice.day === undefined ? "" : dateText(choice.day)}
      onchange={(e) => choose({ day: parseChoice(`day=${e.currentTarget.value}`).day })}
    />
    {#if overview.analyzer?.describe != null || choice.sure}
      <button
        class={["button", choice.sure && "main"]}
        type="button"
        aria-pressed={choice.sure ?? false}
        title="Leaves out events where the language model does not see what the detector reported"
        onclick={() => choose({ sure: choice.sure ? undefined : true })}>Hide doubtful</button
      >
    {/if}
    {#if filtered}<a class="button" href="#events">Show all</a>{/if}
  </div>
</div>

{#if loaded !== query && !failed}
  <p class="mute empty">{searching ? "Searching…" : "Loading…"}</p>
{:else if failed && (loaded !== query || !events.length)}
  <p class="mute empty">
    {searching
      ? "Searching does not work right now. Trying again."
      : overview.analyzer?.seen_ms ? "The list cannot be read right now. Trying again." : "Detection has not been started yet."}
  </p>
{:else if !events.length}
  <div class="empty">
    <Cat size={64} asleep />
    <h2>{filtered ? "Nothing like that" : "Nothing yet"}</h2>
    <p class="mute">
      {filtered ? "No event matches this choice." : "People, vehicles and animals will show up here once a camera sees them."}
    </p>
  </div>
{:else}
  {#if waiting.length}
    <button class="button main new" type="button" onclick={showNew}>
      Show {waiting.length} new
    </button>
  {/if}
  {#each groups as day (day.start)}
    <section>
      <h2>{day.title}</h2>
      <div class="grid">
        {#each day.events as e (e.id)}
          {#if hasRecording(e, cameras.get(e.camera)?.oldest_ms)}
            <a class="card event" href="#camera/{e.camera}/{Math.max(e.start_ms - LEAD, 0)}" title="Play the recording">
              {@render content(e)}
            </a>
          {:else}
            <div class="card event" title="The recording has been deleted already">{@render content(e)}</div>
          {/if}
        {/each}
      </div>
    </section>
  {/each}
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
  .filters,
  .objects,
  .rest {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .filters {
    justify-content: space-between;
    gap: 12px;
  }
  select.button {
    max-width: 220px;
    text-overflow: ellipsis;
  }
  input.button {
    display: inline-block;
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
    display: block;
    min-width: 0;
    overflow: hidden;
  }
  a.event:hover {
    border-color: var(--edge);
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
  @media (max-width: 760px) {
    .objects {
      flex-wrap: nowrap;
      margin: 0 -16px;
      padding: 2px 16px;
      overflow-x: auto;
    }
    .objects > * {
      flex: none;
    }
    .rest {
      width: 100%;
    }
    .rest > * {
      flex: 1 0 140px;
      min-width: 0;
    }
    .grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 10px;
    }
    .text {
      padding: 8px 11px 9px;
    }
  }
</style>
