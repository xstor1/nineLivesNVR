<script lang="ts">
  /** Moments that people or other programs have marked. */
  import { deleteBookmark, getBookmarks, type Overview } from "./api.ts";
  import { type Bookmark, byDay, detailsOf, find, titleOf } from "./bookmarks.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import Moment from "./Moment.svelte";
  import { time } from "./now.svelte.ts";

  let { overview, watches }: { overview: Overview; watches: boolean } = $props();

  let latest = $state.raw<{ bookmarks: Bookmark[]; more: boolean }>();
  let older = $state.raw<{ bookmarks: Bookmark[]; more: boolean }>();
  let failed = $state(false);
  let words = $state("");
  let busy = $state(false);
  let chosen = $state.raw<Bookmark>();
  let problem = $state("");
  let deleting = $state<HTMLDialogElement>();

  async function load() {
    const found = await getBookmarks({}).catch(() => undefined);
    failed = !found;
    latest = found ?? latest;
  }
  $effect(() => {
    void load();
    const timer = setInterval(() => !document.hidden && load(), 10_000);
    return () => clearInterval(timer);
  });

  /** New ones push the last of the first page out, so both are put together by their number. */
  const all = $derived.by(() => {
    const seen = new Map([...(latest?.bookmarks ?? []), ...(older?.bookmarks ?? [])].map((b) => [b.id, b]));
    return [...seen.values()].sort((a, b) => b.start_ms - a.start_ms || b.id - a.id);
  });
  const more = $derived((older ?? latest)?.more ?? false);
  async function loadOlder() {
    const last = all.at(-1);
    if (!last || busy) return;
    busy = true;
    // Several can begin at the same moment.
    const found = await getBookmarks({ to: last.start_ms + 1 }).catch(() => undefined);
    failed = !found;
    if (found) older = { bookmarks: [...(older?.bookmarks ?? latest?.bookmarks ?? []), ...found.bookmarks], more: found.more };
    busy = false;
  }

  const camera = (name: string) => overview.cameras.find((c) => c.name === name);
  const title = (name: string) => camera(name)?.title ?? name;
  const shown = $derived(byDay(find(all, words, title), time.now));
  /** The recording may be deleted by now, or the camera removed. */
  const isThere = (b: Bookmark) => {
    const oldest = camera(b.camera)?.oldest_ms;
    return oldest !== null && oldest !== undefined && b.end_ms >= oldest;
  };

  async function remove() {
    if (!chosen || busy) return;
    busy = true;
    try {
      const { id } = chosen;
      await deleteBookmark(id);
      const without = (page: typeof latest) => page && { ...page, bookmarks: page.bookmarks.filter((b) => b.id !== id) };
      [latest, older] = [without(latest), without(older)];
      deleting?.close();
    } catch {
      problem = "It could not be deleted. Try again.";
    }
    busy = false;
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("dialog, input"))) location.hash = "home";
  }}
/>

<Header title="Bookmarks">
  {#snippet detail()}Moments somebody has marked{/snippet}
</Header>

{#if !latest}
  <p class="mute empty">{failed ? "This cannot be read right now. Trying again." : "Loading…"}</p>
{:else if !all.length}
  <div class="mute empty">
    <p>Nothing has been marked yet.</p>
    <p>
      {#if !watches}Open a camera and press Bookmark. A doorbell or an alarm can do it by itself with a key from
        <a href="#settings/people">Accounts</a>.{:else}Who may change things can do that below the picture of a camera.{/if}
    </p>
  </div>
{:else}
  {#if all.length > 6}
    <input class="input" type="search" placeholder="Find by words, camera or program" aria-label="Find by words, camera or program" bind:value={words} />
  {/if}
  {#if !shown.length}<p class="mute empty">{more ? `Not among the latest ${all.length}.` : "No bookmark matches."}</p>{/if}
  {#each shown as { day, list } (day)}
    <section class="card">
      <h2 class="small mute">{day}</h2>
      <ul>
        {#each list as b (b.id)}
          {const there = $derived(isThere(b))}
          <li>
            <svelte:element this={there ? "a" : "div"} class="one" href={there ? `#camera/${b.camera}/${b.start_ms}` : undefined}>
              <span class="thumb">{#if there}<Moment camera={b.camera} at={b.start_ms} />{/if}</span>
              <span class="text">
                <b>{titleOf(b)}</b>
                <span class="small mute">{detailsOf(b, title(b.camera))}{there ? "" : " · no longer recorded"}</span>
              </span>
            </svelte:element>
            {#if !watches}
              <button
                class="button icon"
                type="button"
                aria-label="Delete {titleOf(b)}"
                title="Delete"
                onclick={() => {
                  chosen = b;
                  problem = "";
                  deleting?.showModal();
                }}><Icon name="close" size={18} /></button
              >
            {/if}
          </li>
        {/each}
      </ul>
    </section>
  {/each}
  {#if more}<button class="button older" type="button" disabled={busy} onclick={loadOlder}>{busy ? "Loading…" : words ? "Look further back" : "Show older"}</button>{/if}
{/if}

<dialog bind:this={deleting} class="card" aria-labelledby="deleting">
  <h2 id="deleting">Delete {chosen ? titleOf(chosen) : ""}?</h2>
  <p class="mute">{chosen ? detailsOf(chosen, title(chosen.camera)) : ""}<br />The recording stays, but not longer than others.</p>
  {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
  <div class="row">
    <button class="button" type="button" onclick={() => deleting?.close()}>Keep</button>
    <button class="button main" type="button" disabled={busy} onclick={remove}>Delete</button>
  </div>
</dialog>

<style>
  .input {
    max-width: 420px;
  }
  section {
    max-width: 860px;
    padding: 16px 20px 8px;
  }
  h2.small {
    font-weight: 500;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    border-bottom: 1px solid var(--line);
  }
  li:last-child {
    border-bottom: 0;
  }
  .one {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 16px;
    min-width: 0;
    padding: 12px 0;
  }
  a.one:hover b {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .thumb {
    position: relative;
    flex: none;
    width: 112px;
    aspect-ratio: 16 / 9;
    overflow: hidden;
    border-radius: 8px;
    background: var(--fill);
  }
  .text {
    display: grid;
    min-width: 0;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  .text b {
    font-weight: 500;
  }
  .older {
    justify-self: start;
  }
  .empty {
    padding: 72px 16px;
    text-align: center;
  }
  .empty a {
    text-decoration: underline;
  }
  dialog {
    width: min(420px, 100% - 32px);
    padding: 24px;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  dialog p {
    margin-top: 12px;
  }
  dialog .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 20px;
  }
  @media (max-width: 760px) {
    section {
      padding: 14px 16px 4px;
    }
    .thumb {
      width: 88px;
    }
    .one {
      gap: 12px;
    }
  }
</style>
