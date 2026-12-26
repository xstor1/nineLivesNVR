<script lang="ts">
  import type { Overview } from "./api.ts";
  import Cat from "./Cat.svelte";
  import Icon, { type IconName } from "./Icon.svelte";
  import { mayLeave, menu } from "./menu.svelte.ts";
  import { modeName } from "./mode.ts";
  import { time } from "./now.svelte.ts";
  import { type Item, menuOf } from "./pages.ts";
  import { percent } from "./system.ts";

  interface Props {
    app: string;
    overview: Overview;
    /** The page that is open. */
    page: string;
    onlogout?: () => void;
    /** This person may change nothing. */
    watches: boolean;
    /** This person sees only some cameras, and nothing about the computer. */
    limited: boolean;
  }
  let { app, overview, page, onlogout, watches, limited }: Props = $props();

  let drawer = $state<HTMLDialogElement>();

  const items = $derived(menuOf(overview, watches, limited));
  const news = $derived(overview.new?.count ?? 0);
  /** The processor, the graphics card if there is one, and the disk with the recordings. */
  const loads = $derived(
    (
      [
        ["disk", "Disk", overview.load?.disk ?? null],
        ["gpu", "Graphics card", overview.load?.gpu ?? null],
        ["cpu", "Processor", overview.load?.cpu ?? null],
      ] as const
    ).filter(([name, , share]) => name !== "gpu" || share !== null),
  );
  /** A phone has room for a few beside the way to the others. */
  const tabs = $derived(items.look.filter(([name]) => name !== "people" && name !== "bookmarks"));
  const keys = /Mac/.test(navigator.platform) ? "⌘K" : "Ctrl K";
  const icon = (name: string) => (name === "home" ? "cameras" : name) as IconName;

  $effect(() => {
    if (menu.open) drawer?.showModal();
    else drawer?.close();
  });

  function go(event: MouseEvent) {
    const link = event.target instanceof Element ? event.target.closest("a") : null;
    if (!mayLeave(link?.hash ?? "")) event.preventDefault();
    else menu.open = false;
  }
  /** A press beside the content of a dialog hits the dialog itself. */
  function outside(event: MouseEvent & { currentTarget: HTMLDialogElement }) {
    if (event.target === event.currentTarget) event.currentTarget.close();
  }
</script>

<!-- The back button of a phone leads elsewhere, and a turned phone may have room for the whole menu. -->
<svelte:window onhashchange={() => (menu.open = false)} onresize={() => innerWidth > 760 && (menu.open = false)} />

{#snippet links(list: Item[])}
  {#each list as [name, title] (name)}
    <a class="item" href="#{name}" aria-current={page === name ? "page" : undefined} onclick={go}>
      <Icon name={icon(name)} size={20} /><span>{title}</span>
      {#if name === "events" && news}
        <span class="news digits" title="New since you looked last">{news > 99 ? "99+" : news}</span>
      {/if}
    </a>
  {/each}
{/snippet}

{#snippet content()}
  <a class="brand" href="#home" onclick={go}>
    <Cat size={32} asleep={!overview.recorder.running} /><b>{app}</b>
  </a>
  {#if overview.recorder.running && !limited}
    <a class="loads digits" href="#system" onclick={go}>
      {#each loads as [name, title, share] (name)}
        <span class={{ high: (share ?? 0) >= 0.9 }} title="{title} {percent(share)} busy">
          <Icon {name} size={14} /><span class="hidden">{title}</span>{percent(share)}
        </span>
      {/each}
    </a>
  {/if}
  <button
    class="item"
    type="button"
    title="Find a camera, page, time or event"
    onclick={() => {
      menu.open = false;
      menu.finder = true;
    }}><Icon name="search" size={20} /><span>Find</span><kbd class="small">{keys}</kbd></button
  >
  {@render links(items.look)}
  <hr />
  {@render links(items.setup)}
  <div class="end">
    {#if overview.mode && !watches}
      <button
        class="item"
        type="button"
        title="Home, away and a pause of messages"
        onclick={() => {
          menu.open = false;
          menu.mode = true;
        }}><Icon name="bell" size={20} /><span>{modeName(overview.mode, time.now)}</span></button
      >
    {/if}
    {#if onlogout}
      <button class="item" type="button" onclick={onlogout}><Icon name="logout" size={20} /><span>Log out</span></button>
    {/if}
    {#if overview.update}<a class="version fresh" href="#system" onclick={go} title="A newer version is there">New version</a>{/if}
    {#if overview.version}<p class="version digits"><span>Version&nbsp;</span>{overview.version}</p>{/if}
  </div>
{/snippet}

<nav class="side" aria-label="Menu">{@render content()}</nav>

<nav class="tabs" aria-label="Pages">
  {#each tabs as [name, title] (name)}
    <a href="#{name}" aria-current={page === name ? "page" : undefined} onclick={go}>
      <Icon name={icon(name)} size={22} /><span>{title}</span>
      {#if name === "events" && news}<span class="news digits">{news > 99 ? "99+" : news}</span>{/if}
    </a>
  {/each}
  <button type="button" aria-expanded={menu.open} aria-current={tabs.some(([name]) => name === page) ? undefined : "page"} onclick={() => (menu.open = true)}>
    <Icon name="menu" size={22} /><span>More</span>
  </button>
</nav>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog class="drawer" aria-label="Menu" bind:this={drawer} onclose={() => (menu.open = false)} onclick={outside}>
  <!-- Otherwise the first line would look chosen. -->
  <!-- svelte-ignore a11y_autofocus -->
  <nav tabindex="-1" autofocus>{@render content()}</nav>
</dialog>

<style>
  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    height: 100dvh;
    padding: 20px 12px 16px;
    overflow-y: auto;
    background: var(--card);
    border-right: 1px solid var(--line);
  }
  .side {
    position: fixed;
    inset: 0 auto 0 env(safe-area-inset-left);
    z-index: 3;
    width: var(--side);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 18px;
    padding: 4px 10px;
    border-radius: 10px;
    --behind: var(--card);
  }
  .loads {
    display: flex;
    flex: none;
    justify-content: space-between;
    margin: -8px 0 14px;
    padding: 6px 10px;
    border-radius: 10px;
    color: var(--mute);
    font-size: 12px;
    line-height: 16px;
    white-space: nowrap;
  }
  .loads > span {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .loads:hover,
  .high {
    color: var(--ink);
  }
  .high {
    font-weight: 600;
  }
  b {
    font-size: 18px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }
  .item {
    display: flex;
    flex: none;
    align-items: center;
    gap: 14px;
    width: 100%;
    min-height: 44px;
    padding: 0 14px;
    border: 0;
    border-radius: 10px;
    background: none;
    color: var(--mute);
    font-weight: 500;
    text-align: left;
    cursor: pointer;
  }
  .item:hover {
    color: var(--ink);
  }
  .item[aria-current] {
    background: var(--fill);
    color: var(--ink);
  }
  .news {
    min-width: 24px;
    margin-left: auto;
    padding: 0 7px;
    border-radius: 11px;
    background: var(--fill);
    color: var(--ink);
    font-size: 12px;
    line-height: 22px;
    text-align: center;
  }
  [aria-current] .news {
    background: var(--card);
  }
  kbd {
    margin-left: auto;
    font-family: inherit;
  }
  .drawer kbd {
    display: none;
  }
  .tabs {
    position: fixed;
    inset: auto 0 0;
    z-index: 3;
    display: none;
    flex-direction: row;
    gap: 0;
    height: var(--tabs);
    padding: 0 6px env(safe-area-inset-bottom);
    border: 0;
    border-top: 1px solid var(--line);
  }
  .tabs > * {
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    min-width: 0;
    padding: 0;
    border: 0;
    background: none;
    color: var(--mute);
    font-size: 11px;
    font-weight: 500;
    line-height: 14px;
    cursor: pointer;
  }
  .tabs > [aria-current] {
    color: var(--ink);
  }
  .tabs .news {
    position: absolute;
    top: 4px;
    left: calc(50% + 4px);
    min-width: 18px;
    padding: 0 5px;
    background: var(--ink);
    color: var(--on);
    font-size: 11px;
    line-height: 17px;
  }
  hr {
    flex: none;
    width: calc(100% - 28px);
    margin: 10px 14px;
    border: 0;
    border-top: 1px solid var(--line);
  }
  .end {
    margin-top: auto;
    padding-top: 16px;
  }
  .version {
    margin: 8px 14px 0;
    color: var(--mute);
    font-size: 12px;
    line-height: 16px;
  }
  .fresh {
    display: block;
    color: var(--ink);
    font-weight: 500;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  dialog {
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  .drawer nav {
    border: 0;
    outline: 0;
  }
  .drawer {
    width: min(280px, 100% - 56px);
    height: 100dvh;
    max-height: none;
    /* On the side of the button that opens it, where the thumb is. */
    margin: 0 0 0 auto;
    padding: 0;
    border: 0;
    background: none;
  }
  /* Between a phone and a large screen, words are below the pictures. */
  @media (min-width: 761px) and (max-width: 1179px) {
    .side {
      padding: 20px 6px 12px;
    }
    .side .brand {
      justify-content: center;
      padding: 4px 0;
    }
    .side b {
      display: none;
    }
    .side .loads {
      flex-direction: column;
      align-items: center;
      gap: 6px;
      padding: 6px 0;
    }
    .side .news {
      position: absolute;
      top: 4px;
      right: 8px;
      min-width: 20px;
      padding: 0 5px;
      font-size: 11px;
      line-height: 18px;
    }
    .side kbd,
    .side .version span {
      display: none;
    }
    .side .version {
      margin: 8px 0 0;
      text-align: center;
    }
    .side .item {
      position: relative;
      flex-direction: column;
      justify-content: center;
      gap: 5px;
      min-height: 50px;
      padding: 6px 0;
      font-size: 12px;
      line-height: 15px;
      text-align: center;
    }
  }
  @media (max-width: 760px) {
    .side {
      display: none;
    }
    .tabs {
      display: flex;
    }
  }
</style>
