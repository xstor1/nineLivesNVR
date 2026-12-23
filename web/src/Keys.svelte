<script lang="ts">
  /** A list of all keys, which opens with a question mark. */
  import Icon from "./Icon.svelte";
  import { KEYS } from "./keys.ts";
  import { menu } from "./menu.svelte.ts";

  let box = $state<HTMLDialogElement>();
  $effect(() => {
    if (menu.keys) box?.showModal();
    else box?.close();
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class="card"
  aria-labelledby="keys"
  bind:this={box}
  onclose={() => (menu.keys = false)}
  onclick={(e) => e.target === e.currentTarget && e.currentTarget.close()}
>
  <div class="inner">
    <header>
      <h2 id="keys">Keyboard shortcuts</h2>
      <button class="button icon" type="button" aria-label="Close" title="Close" onclick={() => box?.close()}><Icon name="close" /></button>
    </header>
    {#each KEYS as [title, keys] (title)}
      <section>
        <h3 class="small mute">{title}</h3>
        <dl>
          {#each keys as [key, what] (key)}
            <div><dt>{key}</dt><dd>{what}</dd></div>
          {/each}
        </dl>
      </section>
    {/each}
  </div>
</dialog>

<style>
  dialog {
    width: min(680px, 100% - 32px);
    max-height: calc(100dvh - 48px);
    padding: 0;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  .inner {
    display: grid;
    gap: 18px;
    padding: 20px 24px 24px;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h3 {
    margin: 0 0 6px;
    font-weight: 400;
  }
  dl {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(270px, 1fr));
    gap: 0 28px;
    margin: 0;
  }
  dl div {
    display: flex;
    gap: 14px;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
  }
  dt {
    flex: none;
    width: 84px;
    font-weight: 500;
  }
  dd {
    margin: 0;
    color: var(--mute);
  }
</style>
