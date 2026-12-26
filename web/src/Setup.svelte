<script lang="ts">
  /** All cameras with their most important switches, and the groups. */
  import { tick } from "svelte";
  import type { Overview } from "./api.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import {
    arrangeCameras,
    type CameraSetup,
    changeCamera,
    getSetup,
    type Group,
    groupsOf,
    moved,
    saveGroups,
    sentence,
    type Setup,
  } from "./setup.ts";
  import { trouble } from "./status.ts";
  import Switch from "./Switch.svelte";

  let { overview, onsaved }: { overview: Overview; onsaved: () => Promise<void> } = $props();

  let setup = $state.raw<Setup>();
  let problem = $state("");
  let busy = $state(false);
  let attempt = $state(0);
  $effect(() => {
    void attempt;
    getSetup().then(
      (s) => ([setup, problem] = [s, ""]),
      (e) => (problem = sentence(e)),
    );
  });

  const cameras = $derived(setup?.cameras ?? []);
  const groups = $derived(groupsOf(cameras));
  const titleOf = (name: string) => cameras.find((c) => c.name === name)?.title ?? name;

  async function save(work: () => Promise<Setup>): Promise<boolean> {
    if (busy) return false;
    busy = true;
    problem = "";
    try {
      setup = await work();
      await onsaved();
      return true;
    } catch (e) {
      problem = sentence(e);
      return false;
    } finally {
      busy = false;
      order = undefined;
    }
  }

  const host = (c: CameraSetup) => /^rtsp:\/\/([^/?]+)/.exec(c.main)?.[1] ?? "";
  function facts(c: CameraSetup): string {
    return [host(c), c.groups.join(", "), c.sub ? "" : "no second stream"].filter(Boolean).join(" · ");
  }
  function condition(c: CameraSetup): string | undefined {
    if (!c.enabled) return "Off";
    const live = overview.cameras.find((o) => o.name === c.name);
    return live ? (trouble(live, time.now) ?? undefined) : "Starting";
  }

  /** The camera that would no longer be recorded. */
  let stopping = $state<CameraSetup>();
  let stopDialog = $state<HTMLDialogElement>();
  function turn(c: CameraSetup, on: boolean) {
    if (on) return void save(() => changeCamera(c.name, { enabled: true }));
    stopping = c;
    stopDialog?.showModal();
  }

  // Dragging by the handle. While it lasts, the new order is only shown here.
  let order = $state.raw<string[]>();
  let dragged = $state<string>();
  let rows = $state<HTMLElement>();
  const shown = $derived(
    order ? order.flatMap((n) => cameras.find((c) => c.name === n) ?? []) : cameras,
  );
  function drag(event: PointerEvent) {
    if (!dragged || !rows) return;
    const boxes = [...rows.children].map((r) => r.getBoundingClientRect());
    const names = shown.map((c) => c.name);
    const from = names.indexOf(dragged);
    let to = boxes.findIndex((b) => event.clientY < b.top + b.height / 2);
    if (to < 0) to = names.length;
    if (to > from) to -= 1;
    if (to !== from) order = moved(names, from, to);
  }
  function drop() {
    const names = order;
    dragged = undefined;
    if (names) void save(() => arrangeCameras(names));
  }
  async function nudge(event: KeyboardEvent, name: string) {
    const by = { ArrowUp: -1, ArrowDown: 1 }[event.key];
    if (!by) return;
    event.preventDefault();
    const names = cameras.map((c) => c.name);
    const from = names.indexOf(name);
    if (from + by < 0 || from + by >= names.length) return;
    await save(() => arrangeCameras(moved(names, from, from + by)));
    await tick();
    rows?.querySelector<HTMLElement>(`[data-grip="${name}"]`)?.focus();
  }

  let groupDialog = $state<HTMLDialogElement>();
  /** Undefined while a new one is made. */
  let edited = $state<Group>();
  let groupName = $state("");
  let members = $state<string[]>([]);
  let groupProblem = $state("");
  function openGroup(group?: Group) {
    edited = group;
    groupName = group?.name ?? "";
    members = [...(group?.cameras ?? [])];
    groupProblem = "";
    groupDialog?.showModal();
  }
  async function keepGroup() {
    const name = groupName.trim();
    if (!name) return void (groupProblem = "Give the group a name.");
    if (!members.length) return void (groupProblem = "Choose at least one camera.");
    if (groups.some((g) => g.name === name && g.name !== edited?.name))
      return void (groupProblem = "There is a group with this name already.");
    const made: Group = { name, cameras: members };
    const next = edited ? groups.map((g) => (g.name === edited?.name ? { ...made, was: g.name } : g)) : [...groups, made];
    if (await save(() => saveGroups(next))) groupDialog?.close();
    else groupProblem = problem;
  }
  async function dropGroup() {
    if (await save(() => saveGroups(groups.filter((g) => g.name !== edited?.name)))) groupDialog?.close();
    else groupProblem = problem;
  }
</script>

<Header title="Camera setup">
  {#snippet detail()}Add, change and group cameras{/snippet}
  {#snippet actions()}
    <a class="button wide" href="#setup/frigate">Import from Frigate</a>
    <a class="button main" href="#setup/new">Add camera</a>
  {/snippet}
</Header>

{#if problem && !groupDialog?.open}
  <p class="card problem red" role="alert">{problem}</p>
{/if}

{#if !setup}
  {#if problem}
    <div class="empty"><button class="button" type="button" onclick={() => (attempt += 1)}>Try again</button></div>
  {:else}<p class="mute empty">Loading…</p>{/if}
{:else if !cameras.length}
  <p class="mute empty">No camera yet. Add the first one, or <a href="#setup/frigate">take them over from Frigate</a>.</p>
{:else}
  <section class="card list" aria-label="Cameras">
    <div class="head small mute" aria-hidden="true">
      <span></span><span>Detection</span><span>On</span>
    </div>
    <ul bind:this={rows}>
      {#each shown as c (c.name)}
        <li class={{ off: !c.enabled, dragged: dragged === c.name }}>
          <button
            class="grip"
            type="button"
            data-grip={c.name}
            aria-label="Move {c.title ?? c.name}. Arrow keys change its place."
            title="Drag to change the order"
            disabled={busy}
            onpointerdown={(e) => {
              if (e.button !== 0) return;
              e.currentTarget.setPointerCapture(e.pointerId);
              dragged = c.name;
            }}
            onpointermove={drag}
            onpointerup={drop}
            onpointercancel={() => ([dragged, order] = [undefined, undefined])}
            onkeydown={(e) => nudge(e, c.name)}><Icon name="grip" size={20} /></button
          >
          <a class="text" href="#setup/camera/{c.name}">
            <b>{c.title ?? c.name}</b>
            <span class="small mute">{facts(c)}</span>
            {#if condition(c)}<span class={["small", c.enabled && condition(c) !== "Starting" ? "red" : "mute"]}>{condition(c)}</span>{/if}
          </a>
          <Switch
            on={c.enabled && Boolean(c.sub) && setup.defaults.detect && (c.detect.enabled ?? true)}
            disabled={busy || !c.enabled || !c.sub || !setup.defaults.detect}
            label={c.sub ? `Detection on ${c.title ?? c.name}` : "Detection needs a second, smaller stream"}
            onchange={(on) => save(() => changeCamera(c.name, { detect: { enabled: on } }))}
          />
          <Switch on={c.enabled} disabled={busy} label="Record and show {c.title ?? c.name}" onchange={(on) => turn(c, on)} />
          <a class="button edit" href="#setup/camera/{c.name}" aria-label="Edit {c.title ?? c.name}">Edit</a>
        </li>
      {/each}
    </ul>
  </section>
  {#if !setup.defaults.detect}
    <p class="small mute">Detection is switched off for all cameras in <code>nvr.toml</code>.</p>
  {/if}

  <section class="card groups" aria-labelledby="groups">
    <div class="title">
      <h2 id="groups">Groups</h2>
      <button class="button" type="button" onclick={() => openGroup()}>Add group</button>
    </div>
    {#if groups.length}
      <ul>
        {#each groups as g (g.name)}
          <li>
            <div class="text">
              <b>{g.name}</b><span class="small mute">{g.cameras.map(titleOf).join(", ")}</span>
            </div>
            <button class="button" type="button" aria-label="Edit {g.name}" onclick={() => openGroup(g)}>Edit</button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="mute">Groups such as Inside and Outside let you look at some of the cameras only.</p>
    {/if}
  </section>
{/if}

<dialog bind:this={stopDialog} class="card" aria-labelledby="stopping">
  <h2 id="stopping">Turn off {stopping?.title ?? stopping?.name}?</h2>
  <p class="mute">It is not recorded, shown or watched until you turn it on again. Older recordings stay.</p>
  <div class="row">
    <button class="button" type="button" onclick={() => stopDialog?.close()}>Keep recording</button>
    <button
      class="button main"
      type="button"
      onclick={() => {
        stopDialog?.close();
        const name = stopping?.name;
        if (name) void save(() => changeCamera(name, { enabled: false }));
      }}>Turn off</button
    >
  </div>
</dialog>

<dialog bind:this={groupDialog} class="card" aria-labelledby="group">
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void keepGroup();
    }}
  >
    <h2 id="group">{edited ? "Edit group" : "New group"}</h2>
    <input class="input" aria-label="Name of the group" placeholder="Name, such as Outside" maxlength="60" bind:value={groupName} />
    <div class="members" role="group" aria-label="Cameras of the group">
      {#each cameras as c (c.name)}
        <label><input type="checkbox" value={c.name} bind:group={members} />{c.title ?? c.name}</label>
      {/each}
    </div>
    {#if groupProblem}<p class="small red" role="alert">{groupProblem}</p>{/if}
    <div class="row">
      {#if edited}<button class="button first" type="button" disabled={busy} onclick={dropGroup}>Delete group</button>{/if}
      <button class="button" type="button" onclick={() => groupDialog?.close()}>Cancel</button>
      <button class="button main" type="submit" disabled={busy}>Save</button>
    </div>
  </form>
</dialog>

<style>
  .problem {
    padding: 12px 16px;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .list {
    padding: 8px 12px;
  }
  .head,
  .list li {
    display: grid;
    grid-template-columns: 36px minmax(0, 1fr) 64px 64px auto;
    align-items: center;
    column-gap: 8px;
  }
  .head {
    grid-template-columns: minmax(0, 1fr) 64px 64px 66px;
    padding: 6px 0;
    text-align: center;
  }
  .list li {
    min-height: 64px;
    border-top: 1px solid var(--line);
    background: var(--card);
  }
  .dragged {
    position: relative;
    z-index: 1;
    border-radius: 12px;
    box-shadow: var(--shadow);
  }
  .off .text {
    opacity: 0.6;
  }
  .grip {
    display: grid;
    place-items: center;
    width: 36px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: 10px;
    background: none;
    color: var(--mute);
    cursor: grab;
    touch-action: none;
  }
  .grip :global(svg) {
    stroke-width: 2.6;
  }
  .text {
    display: grid;
    gap: 1px;
    min-width: 0;
    padding: 8px 0;
  }
  .text b {
    font-weight: 500;
  }
  .text > * {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .text .small {
    white-space: nowrap;
  }
  a.text:hover b {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .groups {
    padding: 18px 20px 10px;
  }
  .groups > p {
    padding: 4px 0 12px;
  }
  .title,
  .groups li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }
  .title {
    margin-bottom: 8px;
  }
  .groups li {
    min-height: 64px;
    border-top: 1px solid var(--line);
  }
  .empty {
    display: grid;
    justify-items: center;
    padding: 72px 16px;
    text-align: center;
  }
  .empty a {
    text-decoration: underline;
  }
  dialog {
    width: min(440px, 100% - 32px);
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
  .members {
    max-height: 44dvh;
    margin: 14px 0 4px;
    overflow-y: auto;
  }
  .members label {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 4px 8px;
    border-radius: 8px;
    cursor: pointer;
  }
  .members label:hover {
    background: var(--fill);
  }
  .members input {
    flex: none;
    width: 18px;
    height: 18px;
    margin: 0;
    accent-color: var(--ink);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 20px;
  }
  .first {
    margin-right: auto;
  }
  @media (max-width: 760px) {
    .wide,
    .edit {
      display: none;
    }
    .list li {
      grid-template-columns: 32px minmax(0, 1fr) 56px 56px;
      column-gap: 4px;
    }
    .head {
      grid-template-columns: minmax(0, 1fr) 60px 56px;
    }
  }
</style>
