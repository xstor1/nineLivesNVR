<script lang="ts">
  /** One field that leads everywhere. */
  import { untrack } from "svelte";
  import type { Overview } from "./api.ts";
  import { type Entry, suggestions } from "./finder.ts";
  import Icon from "./Icon.svelte";
  import { menu } from "./menu.svelte.ts";
  import { time } from "./now.svelte.ts";
  import { getKnown, type Person } from "./people.ts";

  interface Props {
    overview: Overview;
    pages: Entry[];
    /** The open one. */
    camera?: string;
  }
  let { overview, pages, camera }: Props = $props();

  let box = $state<HTMLDialogElement>();
  let list = $state<HTMLElement>();
  let text = $state("");
  let place = $state(0);
  // What is offered stays the same under the finger while the time goes on.
  let now = $state(0);
  let people = $state.raw<Person[]>([]);
  const named = $derived(Boolean(overview.analyzer?.faces || overview.analyzer?.pets));
  const found = $derived(
    menu.finder
      ? suggestions(text, {
          cameras: overview.cameras,
          people,
          camera,
          pages,
          now,
          search: overview.analyzer?.search ?? false,
          detected: Boolean(overview.analyzer?.seen_ms),
        })
      : [],
  );

  $effect(() => {
    if (!menu.finder) return void box?.close();
    // Only opening counts. Otherwise every second would begin anew.
    [text, place, now] = ["", 0, untrack(() => time.now)];
    box?.showModal();
    // Without names everything else is still found.
    if (untrack(() => named)) getKnown().then((k) => (people = k.people), () => {});
  });
  $effect(() => {
    void [place, found];
    list?.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  });

  function key(event: KeyboardEvent) {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (step && found.length) {
      place = (place + step + found.length) % found.length;
      event.preventDefault();
    } else if (event.key === "Enter" && !event.isComposing) {
      const entry = found[place];
      if (entry) go(entry.href);
      event.preventDefault();
    }
  }
  function go(href: string) {
    box?.close();
    location.hash = href;
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class="card"
  aria-label="Find"
  bind:this={box}
  onclose={() => (menu.finder = false)}
  onclick={(e) => e.target === e.currentTarget && e.currentTarget.close()}
>
  <div class="field">
    <Icon name="search" size={18} />
    <!-- svelte-ignore a11y_autofocus -->
    <input
      type="text"
      role="combobox"
      aria-label="Find a camera, page, time, event or somebody by name"
      aria-expanded="true"
      aria-controls="found"
      aria-activedescendant={found.length ? `found-${place}` : undefined}
      placeholder={overview.analyzer?.seen_ms ? (named ? "Camera, name, 14:30, people last night…" : "Camera, page, 14:30, people last night…") : "Camera, page or 14:30"}
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
      enterkeyhint="go"
      autofocus
      bind:value={text}
      oninput={() => (place = 0)}
      onkeydown={key}
    />
    <button class="close" type="button" aria-label="Close" onclick={() => box?.close()}><Icon name="close" size={18} /></button>
  </div>
  <div class="list" id="found" role="listbox" aria-label="Found" bind:this={list}>
    {#each found as entry, i (`${entry.href} ${entry.title}`)}
      <a
        id="found-{i}"
        role="option"
        tabindex="-1"
        aria-selected={i === place}
        href={entry.href}
        onpointermove={() => (place = i)}
        onclick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey) return;
          e.preventDefault();
          go(entry.href);
        }}><span>{entry.title}</span><span class="small mute">{entry.kind}</span></a
      >
    {:else}
      <p class="mute">Nothing like that.</p>
    {/each}
  </div>
</dialog>

<style>
  dialog {
    width: min(580px, 100% - 24px);
    max-height: min(560px, 100dvh - 24px);
    margin-top: min(14dvh, 120px);
    padding: 0;
    overflow: hidden;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  .field {
    display: flex;
    flex: none;
    align-items: center;
    gap: 12px;
    padding: 6px 8px 6px 18px;
    border-bottom: 1px solid var(--line);
    color: var(--mute);
  }
  input {
    flex: 1;
    min-width: 0;
    height: 44px;
    border: 0;
    outline: 0;
    background: none;
    color: var(--ink);
    font-size: 17px;
  }
  input::placeholder {
    color: var(--mute);
    opacity: 1;
  }
  .close {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border: 0;
    border-radius: 10px;
    background: none;
    color: var(--mute);
    cursor: pointer;
  }
  .list {
    padding: 8px;
    overflow-y: auto;
  }
  a {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-height: 44px;
    padding: 6px 12px;
    border-radius: 10px;
    font-weight: 500;
  }
  a[aria-selected="true"] {
    background: var(--fill);
  }
  a > :first-child {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  a .small {
    flex: none;
    font-weight: 400;
  }
  p {
    padding: 14px 12px;
  }
  @media (max-width: 760px) {
    dialog {
      margin-top: 12px;
    }
  }
</style>
