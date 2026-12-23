<script lang="ts">
  import Icon from "./Icon.svelte";
  import { choosePreviews, previews } from "./previews.svelte.ts";
  import { PREVIEWS } from "./previews.ts";
  import { getTheme, setTheme, THEMES } from "./theme.ts";

  let { onlogout }: { onlogout?: () => void } = $props();
  let open = $state(false);
  let theme = $state(getTheme());
  let box = $state<HTMLElement>();
  let keys = $state<HTMLDialogElement>();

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
    ["F", "Full screen"],
    ["1 to 99", "Show the camera with this number"],
    ["Esc", "Back to all cameras"],
  ];

  function close(event: Event) {
    if (open && event.target instanceof Node && !box?.contains(event.target)) open = false;
  }
  function key(event: KeyboardEvent) {
    if (event.key !== "Escape" || !open) return;
    event.stopPropagation();
    open = false;
    box?.querySelector("button")?.focus();
  }
</script>

<svelte:window onpointerdown={close} onfocusin={close} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="menu" bind:this={box} onkeydown={key}>
  <button class="button icon" type="button" aria-label="More" title="More" aria-expanded={open} onclick={() => (open = !open)}>
    <Icon name="more" />
  </button>
  {#if open}
    <div class="card">
      <p class="small mute">Colours</p>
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
      <p class="small mute">Moving pictures</p>
      <div class="choice" role="group" aria-label="Moving pictures">
        {#each PREVIEWS as name (name)}
          <button type="button" aria-pressed={previews.choice === name} onclick={() => choosePreviews(name)}
            >{MOVING[name]}</button
          >
        {/each}
      </div>
      <p class="small mute hint">
        Auto saves power: with more than 9 cameras, only those with motion or under the pointer move. The others are
        renewed every few seconds.
      </p>
      <a class="item" href="#exports" onclick={() => (open = false)}>Exports</a>
      <a class="item" href="#storage" onclick={() => (open = false)}>Storage</a>
      <a class="item" href="#system" onclick={() => (open = false)}>System</a>
      <a class="item" href="#zones" onclick={() => (open = false)}>Zones</a>
      <button
        class="item"
        type="button"
        onclick={() => {
          open = false;
          keys?.showModal();
        }}>Keyboard shortcuts</button
      >
      {#if onlogout}<button class="item" type="button" onclick={onlogout}>Log out</button>{/if}
    </div>
  {/if}
</div>

<dialog bind:this={keys} class="card" aria-labelledby="keys" onkeydown={(e) => e.stopPropagation()}>
  <h2 id="keys">Keyboard shortcuts</h2>
  <dl>
    {#each KEYS as [name, what] (name)}
      <dt>{name}</dt>
      <dd>{what}</dd>
    {/each}
  </dl>
  <button class="button main" type="button" onclick={() => keys?.close()}>Close</button>
</dialog>

<style>
  .menu {
    position: relative;
  }
  .menu .card {
    position: absolute;
    top: 52px;
    right: 0;
    z-index: 5;
    display: grid;
    gap: 2px;
    width: 240px;
    padding: 6px;
    box-shadow: var(--shadow);
  }
  p {
    margin: 8px 12px 4px;
  }
  p.hint {
    margin-bottom: 8px;
    line-height: 18px;
  }
  a.item {
    display: flex;
    align-items: center;
  }
  .item {
    min-height: 44px;
    padding: 0 12px;
    border: 0;
    border-radius: 8px;
    background: none;
    text-align: left;
    cursor: pointer;
  }
  .item:hover {
    background: var(--fill);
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
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 10px 20px;
    margin: 16px 0 24px;
  }
  dt {
    font-weight: 500;
  }
  dd {
    margin: 0;
    color: var(--mute);
  }
</style>
