<script lang="ts">
  /** Parts of recordings that are kept until somebody deletes them. */
  import {
    deleteExport,
    type Export,
    exportFileUrl,
    exportPictureUrl,
    exportVideoUrl,
    getExports,
    type Overview,
    renameExport,
  } from "./api.ts";
  import { detailsOf, find, isWaiting, isYoung, nameOfFile, progress, titleOf } from "./exports.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import ShareBox from "./ShareBox.svelte";
  import { size } from "./storage.ts";

  let { overview, id, watches }: { overview: Overview; id?: string; watches: boolean } = $props();

  let list = $state.raw<Export[]>();
  let failed = $state(false);
  let words = $state("");
  let broken = $state<string>();
  /** The one that is being renamed or deleted, and what went wrong with it. */
  let chosen = $state.raw<Export>();
  let name = $state("");
  let problem = $state("");
  let busy = $state(false);
  let renaming = $state<HTMLDialogElement>();
  let deleting = $state<HTMLDialogElement>();
  let sharing = $state<ShareBox>();

  async function load() {
    const found = await getExports().catch(() => undefined);
    failed = !found;
    list = found ?? list;
  }
  const waiting = $derived(list?.some(isWaiting) ?? false);
  $effect(() => {
    if (!overview.exports) return;
    void load();
    const timer = setInterval(() => !document.hidden && load(), waiting ? 1500 : 20_000);
    return () => clearInterval(timer);
  });

  const open = $derived(id === undefined ? undefined : list?.find((e) => e.id === id));
  const shown = $derived(find(list ?? [], words));
  const bytes = $derived((list ?? []).reduce((sum, e) => sum + e.bytes, 0));
  const count = $derived(list?.length ?? 0);
  /** The camera, if its recording of that time still exists. */
  const around = $derived(
    open && overview.cameras.find((c) => c.name === open.camera && isYoung(open, c.oldest_ms)),
  );

  function ask(e: Export, dialog: HTMLDialogElement | undefined) {
    chosen = e;
    name = e.name ?? "";
    problem = "";
    dialog?.showModal();
  }
  async function act(work: (e: Export) => Promise<void>, dialog: HTMLDialogElement | undefined, words: string) {
    if (!chosen || busy) return;
    busy = true;
    try {
      await work(chosen);
      await load();
      dialog?.close();
    } catch {
      problem = words;
    }
    busy = false;
  }
  const rename = () => act((e) => renameExport(e.id, name), renaming, "The name could not be changed. Try again.");
  const remove = () =>
    act(
      async (e) => {
        await deleteExport(e.id);
        if (id === e.id) location.hash = "exports";
      },
      deleting,
      "It could not be deleted. Try again.",
    );
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== "Escape" || (e.target instanceof HTMLElement && e.target.closest("dialog, input"))) return;
    location.hash = id === undefined ? "home" : "exports";
  }}
/>

{#snippet actions(e: Export)}
  {#if e.done === 1}
    <a class="button" href={exportFileUrl(e.id)} download={nameOfFile(e)}>Download</a>
    {#if !watches}
      <button class="button" type="button" onclick={() => sharing?.open(e)}>{e.link_until_ms ? "Shared" : "Share"}</button>
      <button class="button" type="button" onclick={() => ask(e, renaming)}>Rename</button>
    {/if}
  {/if}
  {#if !watches}
    <button class="button" type="button" onclick={() => ask(e, deleting)}>{isWaiting(e) ? "Cancel" : "Delete"}</button>
  {/if}
{/snippet}

<Header title={open ? titleOf(open) : "Exports"} top={id === undefined}>
  {#snippet lead()}
    <a class="button icon" href="#exports" aria-label="Back to all exports" title="Back to all exports"><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}
    {#if open}{detailsOf(open, time.now)}{:else if count}{count === 1 ? "1 video" : `${count} videos`}, {size(bytes)}{:else}Videos kept
      for good{/if}
  {/snippet}
</Header>

{#if !overview.exports}
  <p class="mute empty">
    Exports are switched off. Add <code>exports</code> with a directory to <code>[storage]</code> in the configuration file.
  </p>
{:else if !list}
  <p class="mute empty">{failed ? "This cannot be read right now. Trying again." : "Loading…"}</p>
{:else if id !== undefined}
  {#if !open}
    <p class="mute empty">This export does not exist any more. <a href="#exports">All exports</a></p>
  {:else}
    <section class="card one">
      {#if open.done < 1}
        <p class="mute empty">{progress(open)}</p>
      {:else if broken === open.id}
        <p class="mute empty">This browser cannot play it. Download it and open it in a video player.</p>
      {:else}
        {#key open.id}
          <!-- svelte-ignore a11y_media_has_caption -->
          <video
            controls
            autoplay
            muted
            playsinline
            preload="metadata"
            poster={open.picture ? exportPictureUrl(open.id) : undefined}
            src={exportVideoUrl(open.id)}
            onerror={() => (broken = open.id)}
          ></video>
        {/key}
      {/if}
      <div class="row">
        {#if around}<a class="button" href="#camera/{around.name}/{open.start_ms}">Show in the recording</a>{/if}
        {@render actions(open)}
      </div>
    </section>
  {/if}
{:else if !list.length}
  <div class="mute empty">
    <p>Nothing has been exported yet.</p>
    <p>Open a camera, press the arrow at the top, choose a part and press Keep on server.</p>
  </div>
{:else}
  {#if list.length > 6}
    <input class="input" type="search" placeholder="Find by name or camera" aria-label="Find by name or camera" bind:value={words} />
  {/if}
  {#if !shown.length}<p class="mute empty">No export matches.</p>{/if}
  <ul>
    {#each shown as e (e.id)}
      <li class="card">
        <a class="picture" href="#exports/{e.id}" aria-label="Play {titleOf(e)}" tabindex="-1">
          {#if e.picture}<img src={exportPictureUrl(e.id)} alt="" loading="lazy" />{/if}
          {#if e.done === 1}<span class="play"><Icon name="play" /></span>{/if}
        </a>
        <div class="text">
          <h2><a href="#exports/{e.id}">{titleOf(e)}</a></h2>
          <p class="small mute">{detailsOf(e, time.now)}</p>
          {#if e.done < 1}
            <p class={["small", e.error && "red"]} role="status">{progress(e)}</p>
            {#if !e.error}<progress max="1" value={e.done} aria-label="Progress"></progress>{/if}
          {/if}
        </div>
        <div class="row">{@render actions(e)}</div>
      </li>
    {/each}
  </ul>
{/if}

<ShareBox bind:this={sharing} onchanged={load} />

<dialog bind:this={renaming} class="card" aria-labelledby="renaming">
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void rename();
    }}
  >
    <h2 id="renaming">Rename</h2>
    <!-- svelte-ignore a11y_autofocus -->
    <input class="input" aria-label="Name" maxlength="100" placeholder={chosen?.title} autofocus bind:value={name} />
    {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
    <div class="row">
      <button class="button" type="button" onclick={() => renaming?.close()}>Cancel</button>
      <button class="button main" type="submit" disabled={busy}>Save</button>
    </div>
  </form>
</dialog>

<dialog bind:this={deleting} class="card" aria-labelledby="deleting">
  <h2 id="deleting">Delete {chosen ? titleOf(chosen) : ""}?</h2>
  <p class="mute">
    {chosen ? detailsOf(chosen, time.now) : ""}<br />The video is removed from the server. This cannot be undone.
  </p>
  {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
  <div class="row">
    <button class="button" type="button" onclick={() => deleting?.close()}>Keep</button>
    <button class="button main" type="button" disabled={busy} onclick={remove}>Delete</button>
  </div>
</dialog>

<style>
  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(320px, 100%), 1fr));
    gap: 20px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .picture {
    position: relative;
    display: block;
    aspect-ratio: 16 / 9;
    background: var(--fill);
  }
  img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .play {
    position: absolute;
    right: 12px;
    bottom: 12px;
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 22px;
    background: rgb(17 17 19 / 0.72);
    color: #fff;
  }
  .text {
    flex: 1;
    padding: 14px 16px 0;
  }
  h2 {
    overflow-wrap: anywhere;
  }
  h2 a:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 14px 16px 16px;
  }
  progress {
    width: 100%;
    height: 6px;
    margin-top: 8px;
    accent-color: var(--ink);
  }
  .one {
    overflow: hidden;
  }
  video {
    display: block;
    width: 100%;
    max-height: calc(100dvh - 220px);
    background: #000;
  }
  .empty {
    padding: 72px 16px;
    text-align: center;
  }
  .empty a {
    text-decoration: underline;
  }
  .input {
    max-width: 420px;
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
  dialog h2 {
    margin-bottom: 14px;
  }
  dialog .row {
    justify-content: flex-end;
    padding: 20px 0 0;
  }
</style>
