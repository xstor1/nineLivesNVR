<script lang="ts">
  /** Takes cameras over from the configuration of Frigate. */
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import type { Overview } from "./api.ts";
  import { menu, nothing } from "./menu.svelte.ts";
  import { meaning } from "./settings.ts";
  import { type Candidate, type Candidates, readFrigate, saveGeneral, sentence, takeFrigate } from "./setup.ts";

  let { overview, onsaved }: { overview: Overview; onsaved: () => Promise<void> } = $props();

  let text = $state("");
  let found = $state.raw<Candidates>();
  let variables = $state<Record<string, string>>({});
  /** Those that have been asked for, so that a mistake can be corrected. */
  let asked = $state<string[]>([]);
  let chosen = $state<string[]>([]);
  /** Cameras that are there already keep what they have, unless somebody wants it otherwise. */
  const others = $derived(overview.cameras.length);
  // svelte-ignore state_referenced_locally
  let takeDays = $state(!others);
  /** The cameras were added, only the rest is missing. */
  let taken = $state(false);
  let problem = $state("");
  let busy = $state(false);

  const days = $derived.by(() => {
    const s = found?.storage;
    if (!s || !Object.keys(s).length) return "";
    const text = (n?: number) => String(n ?? "");
    return meaning({ keep: text(s.keep_days), motion: text(s.keep_motion_days), events: text(s.keep_events_days) });
  });
  const unknown = $derived(asked.filter((v) => !variables[v]));

  async function read() {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      const first = !found;
      found = await readFrigate(text, variables);
      asked = [...new Set([...asked, ...found.missing])];
      if (first) chosen = found.cameras.filter((c) => c.possible && !c.known).map((c) => c.name);
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
  async function open(input: HTMLInputElement) {
    const file = input.files?.[0];
    if (!file) return;
    if (file.size > 1_000_000) return void (problem = "This file is too large to be a configuration.");
    text = await file.text();
    input.value = "";
    await read();
  }
  async function take() {
    if (busy || !chosen.length) return;
    busy = true;
    problem = "";
    try {
      // They would be refused if this is tried again.
      if (!taken) await takeFrigate(text, variables, chosen);
      taken = true;
      if (takeDays && days) await saveGeneral({ storage: found?.storage ?? {} });
      await onsaved();
      location.hash = "setup";
    } catch (e) {
      problem = (taken ? "The cameras were added, but not how long recordings stay. " : "") + sentence(e);
      busy = false;
    }
  }
  $effect(() => {
    menu.unsaved = () => (text.trim() && !busy && !taken ? "No camera has been added yet. Leave anyway?" : "");
    return () => void (menu.unsaved = nothing);
  });
  function again() {
    [found, asked, variables, chosen, problem] = [undefined, [], {}, [], ""];
  }

  const many = (n: number, one: string) => (n === 1 ? `1 ${one}` : `${n} ${one}s`);
  function facts(c: Candidate): string {
    if (!c.possible) return c.host ?? "";
    return [
      c.host,
      c.groups.join(", "),
      c.enabled ? "" : "switched off",
      c.detect ? (c.objects ?? []).join(", ") : "no detection",
      c.zones ? many(c.zones, "zone") : "",
      c.masks ? many(c.masks, "ignored area") : "",
    ]
      .filter(Boolean)
      .join(" · ");
  }
  const KNOWN = { name: "A camera with this name exists already.", device: "This device is recorded already." };
</script>

<Header title="Import from Frigate" top={false}>
  {#snippet lead()}
    <a class="button icon" href="#setup" aria-label="Back to all cameras" title="Back to all cameras"><Icon name="back" /></a>
  {/snippet}
  {#snippet detail()}Cameras, groups, zones and what to look for{/snippet}
</Header>

{#if !found}
  <section class="card">
    <p>
      Choose the file <code>config.yml</code> of Frigate, or paste its text. You see what was found before anything is saved.
      The file stays on your server and is not kept.
    </p>
    <textarea
      class="input"
      aria-label="Configuration of Frigate"
      placeholder={"cameras:\n  front_door:\n    ffmpeg:\n      inputs: …"}
      spellcheck="false"
      autocapitalize="off"
      bind:value={text}
    ></textarea>
    {#if problem}<p class="red" role="alert">{problem}</p>{/if}
    <div class="row">
      <label class="button">Choose a file<input class="hidden" type="file" accept=".yml,.yaml,.txt" onchange={(e) => open(e.currentTarget)} /></label>
      <button class="button main" type="button" disabled={busy || !text.trim()} onclick={read}>{busy ? "Reading…" : "Continue"}</button>
    </div>
  </section>
{:else}
  {#if asked.length}
    <form
      class="card"
      onsubmit={(e) => {
        e.preventDefault();
        void read();
      }}
    >
      <h2>Passwords from outside the file</h2>
      <p class="mute">Frigate got these from its environment, for example from <code>docker-compose.yml</code>.</p>
      {#each asked as name (name)}
        <label class="field">{name}<input class="input" type="password" autocomplete="off" bind:value={variables[name]} /></label>
      {/each}
    </form>
  {/if}
  <section class="card">
    <h2>{many(found.cameras.length, "camera")} found</h2>
    <ul>
      {#each found.cameras as c (c.name)}
        <li>
          <label class={{ off: !c.possible }}>
            <input type="checkbox" value={c.name} disabled={!c.possible} bind:group={chosen} />
            <span class="text">
              <b>{c.title ?? c.name}</b>
              {#if facts(c)}<span class="small mute">{facts(c)}</span>{/if}
              {#if c.known}<span class="small">{KNOWN[c.known]}</span>{/if}
              {#each c.notes as note (note)}<span class="small mute">{note}</span>{/each}
            </span>
          </label>
        </li>
      {/each}
      {#if days}
        <li>
          <label>
            <input type="checkbox" bind:checked={takeDays} />
            <span class="text"><b>How long recordings stay</b><span class="small mute">{days}
              {others ? `This would also change the ${many(others, "camera")} you already have.` : "This counts for all cameras."}</span></span>
          </label>
        </li>
      {/if}
    </ul>
    {#if problem}<p class="red" role="alert">{problem}</p>{/if}
    {#if unknown.length && chosen.length}
      <p class="small red">Fill in {unknown.join(", ")} first, or the cameras refuse the login.</p>
    {/if}
    <div class="row">
      <button class="button" type="button" onclick={again}>Another file</button>
      <button class="button main" type="button" disabled={busy || !chosen.length || unknown.length > 0} onclick={take}
        >{busy ? "Adding…" : chosen.length ? `Add ${many(chosen.length, "camera")}` : "Add cameras"}</button
      >
    </div>
  </section>
{/if}

<style>
  section,
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
    max-width: 860px;
    padding: 20px 24px 24px;
  }
  textarea.input {
    height: min(420px, 50dvh);
    padding: 12px 14px;
    font: 13px/20px ui-monospace, monospace;
    resize: vertical;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
  .row label:focus-within {
    outline: 2px solid var(--ink);
    outline-offset: 2px;
  }
  .field {
    display: grid;
    gap: 6px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    border-top: 1px solid var(--line);
  }
  li label {
    display: flex;
    gap: 14px;
    padding: 12px 4px;
    cursor: pointer;
  }
  .off {
    cursor: default;
  }
  .off b {
    color: var(--mute);
  }
  li input {
    flex: none;
    width: 18px;
    height: 18px;
    margin: 2px 0 0;
    accent-color: var(--ink);
  }
  .text {
    display: grid;
    gap: 2px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .text b {
    font-weight: 500;
  }
  @media (max-width: 760px) {
    section,
    form {
      padding: 16px;
    }
  }
</style>
