<script module lang="ts">
  /** The version that has sent this page, also after somebody has looked at another one. */
  let first: string | null | undefined;
</script>

<script lang="ts">
  /** Which version runs, whether there is a newer one, and the button that installs it. */
  import { askUpdate, getUpdate } from "./api.ts";
  import { time } from "./now.svelte.ts";
  import { sentence } from "./setup.ts";
  import { moment } from "./time.ts";
  import { stepOf, told, type UpdateState } from "./update.ts";

  /** The version that has sent this page. */
  let { version }: { version: string | null } = $props();
  // What is loaded later comes from another one.
  // svelte-ignore state_referenced_locally
  first ??= version;
  const before = first;
  const FIRST = 6;

  let known = $state.raw<UpdateState>();
  let busy = $state(false);
  let sure = $state(false);
  let all = $state(false);
  let problem = $state("");
  /** The web itself is exchanged as well, so it is gone for a moment. */
  let gone = $state(false);

  const step = $derived(known && stepOf(known, before));
  const looking = $derived(known?.possible === true && known.looking_ms !== null && step !== "deaf");
  async function load() {
    try {
      known = await getUpdate();
      gone = false;
    } catch {
      gone = true;
    }
  }
  void load();
  $effect(() => {
    const every = step === "running" || looking ? 3000 : 60_000;
    const timer = setInterval(() => !document.hidden && !busy && load(), every);
    return () => clearInterval(timer);
  });
  async function ask(start: boolean) {
    if (busy) return;
    [busy, problem, sure] = [true, "", false];
    try {
      known = await askUpdate(start);
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
</script>

{#if known && step}
  <section class="card" aria-labelledby="version">
    <h2 id="version">Version{#if before}{" "}<span class="digits">{before}</span>{/if}</h2>
    {#if step === "none"}
      <p class="small mute">
        Updates from this page are not set up. Run the command from the installation once more on the server: it brings the newest version, and asks whether this
        page may do that from then on.
      </p>
    {:else if step === "done"}
      <p role="status">{#if known.version}Version <span class="digits">{known.version}</span>{:else}Another version{/if} runs now. This page is still the one from before.</p>
      <button class="button main" type="button" onclick={() => location.reload()}>Load the new page</button>
    {:else}
      {#if known.possible && known.failed && step !== "running"}
        <p class="small red" role="alert">
          Last update{#if known.ended_ms}, {moment(known.ended_ms, time.now)}{/if}: {known.failed} More is in update.log on the server.
        </p>
      {/if}
      <p class={["small", step === "deaf" ? "red" : step !== "new" && "mute"]} role="status">
        {step === "running" && gone ? "The new version is being started. This page is back in a moment." : told(known, step, time.now)}
      </p>
      {#if known.possible && step === "new"}
        <ul class="small">
          {#each all ? known.news : known.news.slice(0, FIRST) as change, i (i)}<li>{change}</li>{/each}
        </ul>
        {#if known.news.length > FIRST && !all}<button class="link small" type="button" onclick={() => (all = true)}>Show all</button>{/if}
        {#if sure}
          <p class="small">
            The new version is built while this one goes on recording. Then it takes its place, which stops recording for some seconds. If no camera is recorded after that,
            this version comes back by itself.
          </p>
        {/if}
      {/if}
      {#if known.possible && known.problem && step !== "running"}<p class="small red">{known.problem}</p>{/if}
      {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
      {#if step !== "running"}
        <div class="row">
          {#if step === "new" && sure}
            <button class="button main" type="button" disabled={busy} onclick={() => ask(true)}>Update now</button>
            <button class="button" type="button" onclick={() => (sure = false)}>Cancel</button>
          {:else}
            {#if step === "new"}<button class="button main" type="button" onclick={() => (sure = true)}>Update…</button>{/if}
            <button class="button" type="button" disabled={busy || looking} onclick={() => ask(false)}>{looking ? "Looking…" : "Look now"}</button>
          {/if}
        </div>
      {/if}
    {/if}
  </section>
{/if}

<style>
  section {
    display: grid;
    justify-items: start;
    gap: 12px;
    padding: 20px 24px;
  }
  p,
  ul {
    max-width: 72ch;
    margin: 0;
  }
  ul {
    display: grid;
    gap: 4px;
    padding-left: 18px;
    overflow-wrap: anywhere;
  }
  h2 span {
    color: var(--mute);
    font-weight: 400;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
  }
</style>
