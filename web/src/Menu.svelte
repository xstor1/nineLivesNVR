<script lang="ts">
  import type { Overview } from "./api.ts";
  import Cat from "./Cat.svelte";
  import Icon, { type IconName } from "./Icon.svelte";
  import { menu } from "./menu.svelte.ts";
  import { choosePreviews, previews } from "./previews.svelte.ts";
  import { PREVIEWS } from "./previews.ts";
  import { percent } from "./system.ts";
  import { getTheme, setTheme, THEMES } from "./theme.ts";

  interface Props {
    app: string;
    overview: Overview;
    /** The page that is open. */
    page: string;
    onlogout?: () => void;
  }
  let { app, overview, page, onlogout }: Props = $props();

  let theme = $state(getTheme());
  let drawer = $state<HTMLDialogElement>();
  let settings = $state<HTMLDialogElement>();

  const NAMES = { system: "Auto", light: "Light", dark: "Dark" };
  const MOVING = { auto: "Auto", all: "All", still: "Still" };
  const KEYS = [
    ["Space", "Pause or play"],
    ["← →", "10 seconds back or forward"],
    [", .", "One picture back or forward"],
    ["G", "Go to a day and time"],
    ["L", "Go to live"],
    ["E", "All events of this camera"],
    ["P N", "Previous and next event"],
    ["S", "Save video or picture"],
    ["I O", "Start and end of what is saved"],
    ["F", "Full screen"],
    ["1 to 99", "Show the camera with this number"],
    ["Esc", "Back to the page before"],
  ];

  const detected = $derived(Boolean(overview.analyzer?.seen_ms));
  const pages = $derived<[name: string, title: string, shown: boolean][]>([
    ["home", "Cameras", true],
    ["events", "Events", detected],
    ["activity", "Activity", detected],
    ["exports", "Exports", overview.exports],
  ]);
  const TOOLS: [name: string, title: string, shown: boolean][] = [
    ["setup", "Camera setup", true],
    ["zones", "Zones", true],
    ["storage", "Storage", true],
    ["system", "System", true],
  ];
  /** The processor, the graphics card if there is one, and the disk with the recordings. */
  const loads = $derived(
    (
      [
        ["disk", "Disk", overview.load.disk],
        ["gpu", "Graphics card", overview.load.gpu],
        ["cpu", "Processor", overview.load.cpu],
      ] as const
    ).filter(([name, , share]) => name !== "gpu" || share !== null),
  );
  const icon = (name: string) => (name === "home" ? "cameras" : name) as IconName;

  $effect(() => {
    if (menu.open) drawer?.showModal();
    else drawer?.close();
  });

  function go(event: MouseEvent) {
    if (!menu.mayLeave()) event.preventDefault();
    else menu.open = false;
  }
  /** A press beside the content of a dialog hits the dialog itself. */
  function outside(event: MouseEvent & { currentTarget: HTMLDialogElement }) {
    if (event.target === event.currentTarget) event.currentTarget.close();
  }
</script>

<!-- The back button of a phone leads elsewhere, and a turned phone may have room for the whole menu. -->
<svelte:window onhashchange={() => (menu.open = false)} onresize={() => innerWidth > 760 && (menu.open = false)} />

{#snippet links(list: [string, string, boolean][])}
  {#each list.filter(([, , shown]) => shown) as [name, title] (name)}
    <a class="item" href="#{name}" aria-current={page === name ? "page" : undefined} onclick={go}>
      <Icon name={icon(name)} size={20} /><span>{title}</span>
    </a>
  {/each}
{/snippet}

{#snippet content()}
  <a class="brand" href="#home" onclick={go}>
    <Cat size={32} asleep={!overview.recorder.running} /><b>{app}</b>
  </a>
  {#if overview.recorder.running}
    <a class="loads digits" href="#system" onclick={go}>
      {#each loads as [name, title, share] (name)}
        <span class={{ high: (share ?? 0) >= 0.9 }} title="{title} {percent(share)} busy">
          <Icon {name} size={14} /><span class="hidden">{title}</span>{percent(share)}
        </span>
      {/each}
    </a>
  {/if}
  {@render links(pages)}
  <hr />
  {@render links(TOOLS)}
  <div class="end">
    <button
      class="item"
      type="button"
      onclick={() => {
        menu.open = false;
        settings?.showModal();
      }}><Icon name="settings" size={20} /><span>Settings</span></button
    >
    {#if onlogout}
      <button class="item" type="button" onclick={onlogout}><Icon name="logout" size={20} /><span>Log out</span></button>
    {/if}
  </div>
{/snippet}

<nav class="side" aria-label="Menu">{@render content()}</nav>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog class="drawer" aria-label="Menu" bind:this={drawer} onclose={() => (menu.open = false)} onclick={outside}>
  <nav>{@render content()}</nav>
</dialog>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog bind:this={settings} class="card settings" aria-labelledby="settings" onkeydown={(e) => e.stopPropagation()} onclick={outside}>
  <div class="inside">
    <h2 id="settings">Settings</h2>
    <h3>Colours</h3>
    <div class="choice" role="group" aria-label="Colours">
      {#each THEMES as name (name)}
        <button
          type="button"
          aria-pressed={theme === name}
          onclick={() => {
            theme = name;
            setTheme(name);
          }}>{NAMES[name]}</button
        >
      {/each}
    </div>
    <h3>Moving pictures</h3>
    <div class="choice" role="group" aria-label="Moving pictures">
      {#each PREVIEWS as name (name)}
        <button type="button" aria-pressed={previews.choice === name} onclick={() => choosePreviews(name)}
          >{MOVING[name]}</button
        >
      {/each}
    </div>
    <p class="small mute">
      Auto saves power: with more than 9 cameras, only those with motion or under the pointer move. The others are
      renewed every few seconds.
    </p>
    <h3 class="desk">Keyboard shortcuts</h3>
    <dl class="desk">
      {#each KEYS as [name, what] (name)}
        <dt>{name}</dt>
        <dd>{what}</dd>
      {/each}
    </dl>
    <button class="button main" type="button" onclick={() => settings?.close()}>Close</button>
  </div>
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
    inset: 0 auto 0 0;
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
  dialog {
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  .drawer {
    width: min(280px, 100% - 56px);
    height: 100dvh;
    max-height: none;
    margin: 0;
    padding: 0;
    border: 0;
    background: none;
  }
  .settings {
    width: min(440px, 100% - 32px);
    padding: 0;
  }
  .inside {
    padding: 24px;
  }
  h3 {
    margin: 22px 0 8px;
    font-size: 15px;
    font-weight: 500;
  }
  .inside p {
    margin-top: 8px;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 8px 20px;
    margin: 0;
  }
  dt {
    font-weight: 500;
  }
  dd {
    margin: 0;
    color: var(--mute);
  }
  .button {
    width: 100%;
    margin-top: 24px;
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
    .side .item {
      flex-direction: column;
      justify-content: center;
      gap: 5px;
      min-height: 56px;
      padding: 6px 0;
      font-size: 12px;
      line-height: 15px;
      text-align: center;
    }
  }
  @media (max-width: 760px) {
    .side,
    .desk {
      display: none;
    }
  }
</style>
