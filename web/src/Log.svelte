<script lang="ts">
  /** Who has logged in, watched, downloaded and changed something. */
  import { getLog, type Overview } from "./api.ts";
  import { byDay, deedOf, detailsOf, KINDS, type LogPage, whoOf } from "./log.ts";
  import { time } from "./now.svelte.ts";
  import { sentence } from "./setup.ts";

  let { overview }: { overview: Overview } = $props();

  let kind = $state("all");
  let page = $state.raw<LogPage>();
  let problem = $state("");
  let busy = $state(false);
  const deeds = $derived(KINDS.find((k) => k[0] === kind)?.[2] ?? []);

  $effect(() => {
    const wanted = deeds;
    let active = true;
    page = undefined;
    getLog(wanted).then(
      (found) => active && ([page, problem] = [found, ""]),
      (e) => active && (problem = sentence(e)),
    );
    return () => (active = false);
  });
  async function older() {
    const [before, wanted] = [page, deeds];
    if (!before || busy) return;
    busy = true;
    try {
      const found = await getLog(wanted, before.entries.at(-1)?.id);
      if (page === before) page = { ...found, entries: [...before.entries, ...found.entries] };
      problem = "";
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
  const title = (name: string) => overview.cameras.find((c) => c.name === name)?.title ?? name;
</script>

<section class="card">
  <h2>Who did what</h2>
  <p class="mute">
    Logins, who has watched or downloaded something, and every change.
    {#if page?.days}Kept for {page.days === 1 ? "one day" : `${page.days} days`}. Nobody can delete it on this page.{/if}
  </p>
  {#if page && !page.days}
    <p class="mute">It is switched off with <code>log_days = 0</code> in <code>nvr.toml</code>.</p>
  {:else}
    <div class="choice" role="group" aria-label="What to show">
      {#each KINDS as [name, words] (name)}
        <button type="button" aria-pressed={kind === name} onclick={() => (kind = name)}>{words}</button>
      {/each}
    </div>
    {#if !page}
      {#if !problem}<p class="mute">Loading…</p>{/if}
    {:else if !page.entries.length}
      <p class="mute">Nothing yet.</p>
    {:else}
      {#each byDay(page.entries, time.now) as { day, list } (day)}
        <h3 class="small mute">{day}</h3>
        <ul>
          {#each list as e (e.id)}
            <li>
              <b class={e.kind === "refused" ? "red" : ""}>{whoOf(e)}</b>
              <span class="what">{deedOf(e, title)}<span class="small mute">{detailsOf(e)}</span></span>
            </li>
          {/each}
        </ul>
      {/each}
      {#if page.more}<button class="button" type="button" disabled={busy} onclick={older}>{busy ? "Loading…" : "Show older"}</button>{/if}
    {/if}
  {/if}
  {#if problem}<p class="red" role="alert">{problem}</p>{/if}
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 14px;
    max-width: 860px;
    padding: 20px 24px 24px;
  }
  .choice {
    flex-wrap: wrap;
    max-width: 100%;
  }
  h3 {
    margin: 6px 0 -10px;
    font-weight: 400;
  }
  ul {
    width: 100%;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-template-columns: 130px 1fr;
    gap: 14px;
    padding: 9px 0;
    border-bottom: 1px solid var(--line);
  }
  b {
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .what {
    display: grid;
    gap: 2px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  li:last-child {
    border-bottom: 0;
  }
  @media (max-width: 560px) {
    section {
      padding: 16px;
    }
    li {
      grid-template-columns: 92px 1fr;
    }
  }
</style>
