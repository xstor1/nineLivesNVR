<script lang="ts">
  /** Switches between home and away, and gives some rest from messages. */
  import { type Overview, setMode } from "./api.ts";
  import type { HomeState } from "./home.ts";
  import Icon from "./Icon.svelte";
  import { menu } from "./menu.svelte.ts";
  import { type Mode, modeText, pausedUntil, PAUSES } from "./mode.ts";
  import { time } from "./now.svelte.ts";
  import { getHome } from "./setup.ts";
  import { moment } from "./time.ts";

  let { mode, onchanged }: { mode: Mode; onchanged: (now: Overview["mode"]) => void } = $props();

  const now = $derived(time.now);
  let busy = $state(false);
  let problem = $state("");
  let box = $state<HTMLDialogElement>();
  $effect(() => {
    if (menu.mode) box?.showModal();
    else box?.close();
  });

  let home = $state.raw<HomeState>();
  $effect(() => {
    if (menu.mode && mode.by === "phones") getHome().then((now) => (home = now), () => {});
  });

  async function change(to: Parameters<typeof setMode>[0]) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      onchanged(await setMode(to));
    } catch {
      problem = "It was not changed. Try again.";
    }
    busy = false;
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog
  class="card"
  aria-labelledby="mode"
  bind:this={box}
  onclose={() => ([menu.mode, problem] = [false, ""])}
  onclick={(e) => e.target === e.currentTarget && e.currentTarget.close()}
>
  <div class="inner">
    <header>
      <h2 id="mode">Messages</h2>
      <button class="button icon" type="button" aria-label="Close" title="Close" onclick={() => box?.close()}><Icon name="close" /></button>
    </header>
    {#if mode.matters}
      <div class="choice" role="group" aria-label="Is somebody at home?">
        <button type="button" aria-pressed={!mode.away} onclick={() => change({ away: false })}>At home</button>
        <button type="button" aria-pressed={mode.away} onclick={() => change({ away: true })}>Away</button>
      </div>
    {/if}
    <p class="small mute" role="status">{modeText(mode, now)}</p>
    {#if mode.by === "phones" && home?.phones.length}
      <ul class="small">
        {#each home.phones as p (p.name)}
          <li><span>{p.name}</span><span class={[!p.home && "mute"]}>{p.home ? "At home" : `Away since ${moment(p.seen_ms, now)}`}</span></li>
        {/each}
      </ul>
    {/if}
    <div class="rest">
      {#if pausedUntil(mode, now)}
        <button class="button main" type="button" onclick={() => change({ quiet_until_ms: 0 })}>Send them again</button>
      {:else}
        <span>Pause</span>
        {#each PAUSES as [title, until] (title)}
          <button class="button" type="button" onclick={() => change({ quiet_until_ms: until(now) })}>{title}</button>
        {/each}
      {/if}
    </div>
    {#if problem}<p class="red" role="alert">{problem}</p>{/if}
    <a class="link small" href="#settings/notifications" onclick={() => box?.close()}>{mode.by === "hand" && mode.matters ? "Whom to tell, and switching by itself" : "Whom to tell about what"}</a>
  </div>
</dialog>

<style>
  dialog {
    width: min(440px, 100% - 32px);
    padding: 0;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  .inner {
    display: grid;
    gap: 16px;
    padding: 20px 24px 24px;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  p {
    margin: 0;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 0;
  }
  .rest {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .rest span {
    width: 100%;
    font-weight: 500;
  }
  .link {
    justify-self: start;
  }
</style>
