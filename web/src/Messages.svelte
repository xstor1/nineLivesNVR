<script lang="ts">
  /** Which events and failures are sent to whom. */
  import { getBookmarks, type Overview, thumbnailUrl } from "./api.ts";
  import type { Bookmark } from "./bookmarks.ts";
  import { eventLink, kindsOf, nameOf, type ObjectName, OBJECTS, zonesBefore } from "./events.ts";
  import { type Rehearsal, rehearsalText } from "./home.ts";
  import { formOfAlarm, formOfRule, isAboutNothing, patchOfRule, type Rule, type RuleForm, secretTopic, summary, trialOfRule, WHEN, wordsToChoose, wrongInRule } from "./messages.ts";
  import { time } from "./now.svelte.ts";
  import { OWN_EVENTS } from "./own.ts";
  import type { General } from "./settings.ts";
  import { getSetup, groupsOf, rehearse, removeRule, saveRule, sendDay, sentence, tryRule } from "./setup.ts";
  import Switch from "./Switch.svelte";
  import { moment } from "./time.ts";

  interface Props {
    overview: Overview;
    general: General;
    onchanged: (now: General) => void;
    /** Something is written that would get lost. */
    unsaved: boolean;
  }
  let { overview, general, onchanged, unsaved = $bindable() }: Props = $props();

  let form = $state<RuleForm>();
  /** Name of the one that is being changed, nothing for a new one. */
  let editing = $state<string>();
  let problem = $state("");
  let busy = $state(false);
  /** What came out of a trial, by name. */
  let trial = $state<{ name: string; text: string; failed: boolean }>();

  const place = { web: location.origin, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone };
  const zones = $derived([...new Set(overview.cameras.flatMap((c) => c.detect?.zones ?? []))].sort());
  const groups = $derived(groupsOf(overview.cameras).map((g) => g.name));
  const titleOf = (name: string) => overview.cameras.find((c) => c.name === name)?.title ?? name;
  const manyOf = (o: ObjectName) => OBJECTS[o][1];
  const before = $derived(formOfRule(general.messages.find((r) => r.name === editing)));
  const changed = $derived(Boolean(form) && JSON.stringify(form) !== JSON.stringify(before));

  $effect(() => {
    unsaved = changed && !busy;
    return () => void (unsaved = false);
  });

  /** What it would have sent until now, while it is being set up. */
  let past = $state.raw<Rehearsal>();
  const trying = $derived(form && JSON.stringify(trialOfRule(form, place.timezone)));
  $effect(() => {
    if (!trying) return void (past = undefined);
    const [rule, stop] = [JSON.parse(trying), new AbortController()];
    // While somebody still types or chooses, nobody asks.
    const soon = setTimeout(() => {
      rehearse(rule).then((all) => !stop.signal.aborted && (past = all), () => !stop.signal.aborted && (past = undefined));
    }, 300);
    return () => {
      clearTimeout(soon);
      stop.abort();
    };
  });

  /** What was marked and what cameras are asked to tell. Without it only the choice is missing. */
  let told = $state.raw<{ own: string[]; marked: Bookmark[] }>({ own: [], marked: [] });
  const words = $derived(form ? wordsToChoose(form.texts, told.own, told.marked, general.users.map((u) => u.name)) : []);
  async function ask() {
    const [setup, marked] = await Promise.allSettled([getSetup(), getBookmarks({})]);
    told = {
      own: setup.status === "fulfilled" ? setup.value.cameras.flatMap((c) => c.own_events ?? []).map((e) => OWN_EVENTS[e]) : [],
      marked: marked.status === "fulfilled" ? marked.value.bookmarks : [],
    };
  }

  function start(rule?: Rule, empty = formOfRule) {
    [editing, problem, trial] = [rule?.name, "", undefined];
    form = rule ? formOfRule(rule) : empty();
    void ask();
    if (!rule) form.url = `https://ntfy.sh/${secretTopic(crypto.getRandomValues(new Uint8Array(20)))}`;
  }
  function choose(format: "ntfy" | "json") {
    if (!form || form.format === format) return;
    if (!editing) form.url = format === "json" ? "" : `https://ntfy.sh/${secretTopic(crypto.getRandomValues(new Uint8Array(20)))}`;
    form.format = format;
  }
  const toggled = <T,>(list: T[], item: T) => (list.includes(item) ? list.filter((i) => i !== item) : [...list, item]);

  async function run(work: Promise<General>, after?: () => void) {
    busy = true;
    problem = "";
    try {
      onchanged(await work);
      after?.();
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
  async function attempt(name: string, send = tryRule) {
    busy = true;
    trial = undefined;
    try {
      await send(name);
      trial = { name, text: "Sent. It should arrive now.", failed: false };
    } catch (e) {
      trial = { name, text: sentence(e), failed: true };
    }
    busy = false;
  }
  function save() {
    if (!form || busy) return;
    problem = wrongInRule(form, editing === undefined) ?? "";
    if (problem) return;
    const name = form.name.trim();
    void run(saveRule(editing, patchOfRule(form, place)), () => {
      form = undefined;
      void attempt(name);
    });
  }
</script>

{#snippet chips(label: string, all: [string, string][], chosen: string[], pick: (name: string) => void, none: string)}
  <div class="field" role="group" aria-label={label}>
    {label}
    <div class="chips">
      {#each all as [name, title] (name)}
        {const on = $derived(chosen.includes(name))}
        <button class={["button", on && "main"]} type="button" aria-pressed={on} onclick={() => pick(name)}>{title}</button>
      {/each}
    </div>
    {#if none && !chosen.length}<span class="small mute">{none}</span>{/if}
  </div>
{/snippet}

{#snippet what(f: RuleForm)}
  {@render chips("What", kindsOf(overview, f.objects), f.objects, (o) => (f.objects = toggled(f.objects, o as ObjectName)), "Everything that is found.")}
  {@render cameras(f)}
  {#if zones.length}
    {@render chips("Zones", zones.map((z) => [z, z]), f.zones, (z) => (f.zones = toggled(f.zones, z)), "Anywhere in the picture.")}
    {const before = $derived([...new Set([...zonesBefore(overview.cameras, f.zones), ...(f.zones.length ? f.cameFrom : [])])])}
    {#if before.length}
      {@render chips("Coming from", before.map((z) => [z, z]), f.cameFrom, (z) => (f.cameFrom = toggled(f.cameFrom, z)), "Anywhere. Choose one to be told who comes in, but not who goes out.")}
    {/if}
  {/if}
  {#if overview.cameras.some((c) => c.detect?.speeds) || f.fast}
    <label class="field">
      Speed
      <span class="unit"><input class="input" inputmode="decimal" placeholder="any" bind:value={f.fast} /> km/h or faster</span>
      <span class="small mute">Only what drove through a zone that measures it. Empty means everything.</span>
    </label>
  {/if}
{/snippet}

{#snippet cameras(f: RuleForm)}
  {const all = $derived([...new Set([...groups, ...f.groups])])}
  {#if all.length}
    {@render chips("Groups of cameras", all.map((g) => [g, g]), f.groups, (g) => (f.groups = toggled(f.groups, g)), "")}
  {/if}
  {@render chips(
    f.groups.length ? "And these cameras" : "Cameras",
    overview.cameras.map((c) => [c.name, c.title]),
    f.cameras,
    (c) => (f.cameras = toggled(f.cameras, c)),
    f.groups.length ? "Only those in the group." : "All cameras.",
  )}
{/snippet}

{#snippet when(f: RuleForm)}
  <div class="field">
    When
    <div class="choice" role="group" aria-label="When">
      {#each WHEN as [name, title] (name)}
        <button type="button" aria-pressed={f.when === name} onclick={() => (f.when = name)}>{title}</button>
      {/each}
    </div>
    {#if f.when !== "always"}<span class="small mute">Home and away are switched at the bottom of the menu, or by themselves: see Home and away on this page.</span>{/if}
  </div>
  <div class="line">
    <div>
      Only at some hours
      {#if f.hours}
        <span class="hours">
          <input class="input" type="time" aria-label="From" bind:value={f.from} /> to
          <input class="input" type="time" aria-label="To" bind:value={f.to} />
        </span>
      {/if}
    </div>
    <Switch on={f.hours} label="Only at some hours" onchange={(on) => (f.hours = on)} />
  </div>
{/snippet}

{#snippet rest(f: RuleForm)}
  <div class="line">
    <div>With a picture</div>
    <Switch on={f.picture} label="With a picture" onchange={(on) => (f.picture = on)} />
  </div>
  <label class="field">
    Pause
    <span class="unit"><input class="input" inputmode="decimal" bind:value={f.pause} /> minutes</span>
    <span class="small mute">After a message, others from the same camera are left out for so long.</span>
  </label>
{/snippet}

{#if form}
  {const f = $derived(form)}
  <form
    class="card"
    onsubmit={(e) => {
      e.preventDefault();
      save();
    }}
  >
    <h2>{editing ? `Change ${editing}` : "New message"}</h2>
    <div class="choice" role="group" aria-label="Send to">
      <button type="button" aria-pressed={f.format === "ntfy"} onclick={() => choose("ntfy")}>Phone</button>
      <button type="button" aria-pressed={f.format === "json"} onclick={() => choose("json")}>Program</button>
    </div>
    <p class="small mute">
      {#if f.format === "ntfy"}
        Install the free app <a class="link" href="https://ntfy.sh" target="_blank" rel="noreferrer">ntfy</a>, tap plus and enter the part
        after the last slash. Messages and pictures go through the server in the address, so whoever knows it can read them. If you
        switch off <em>With a picture</em> below, only text leaves your home, and a press on the message opens the event here. ntfy can also run on a server of
        your own.
      {:else}
        A webhook. The address gets JSON with the event and its picture, for example a webhook of Home Assistant or n8n.
      {/if}
    </p>
    <div class="two">
      <label class="field">Name<input class="input" maxlength="64" placeholder="My phone" bind:value={form.name} /></label>
      <label class="field"
        >Address<input
          class="input"
          autocapitalize="off"
          autocomplete="off"
          spellcheck="false"
          placeholder={editing ? "Stays as it is" : "https://"}
          bind:value={form.url}
        /></label
      >
      <label class="field"
        >Token<input
          class="input"
          type="password"
          autocomplete="off"
          placeholder={general.messages.find((r) => r.name === editing)?.token ? "Stays as it is" : "Only if the server needs one"}
          bind:value={form.token}
        /></label
      >
    </div>
    <hr />
    <div class="title">
      <h3>Events</h3>
      <Switch on={f.events} label="Events" onchange={(on) => (f.events = on)} />
    </div>
    {#if f.events}
      {@render what(f)}
      {@render when(f)}
      {#if general.values.describe?.server}
        <div class="line">
          <div>
            Wait for the second check
            <span class="small mute">The language model looks first, so a cat that was taken for a person wakes nobody. Takes some seconds after the event ends, a minute at most.</span>
          </div>
          <Switch on={f.checked} label="Wait for the second check" onchange={(on) => (f.checked = on)} />
        </div>
      {/if}
      <div class="line">
        <div>
          As an alarm
          <span class="small mute"
            >With the highest priority: the phone vibrates for longer. On Android it can ring in Do Not Disturb too, if you allow that for this priority in the
            settings of ntfy.</span
          >
        </div>
        <Switch on={f.alarm} label="As an alarm" onchange={(on) => (f.alarm = on)} />
      </div>
      {@render rest(f)}
      {#if past}
        {const said = $derived(rehearsalText(past, f.when, time.now, titleOf))}
        <div class="past" role="status">
          <span>{said.text}</span>
          {#if said.hint}<span class="small mute">{said.hint}</span>{/if}
          {#if past.latest.length}
            <div class="pictures">
              {#each past.latest as e (e.id)}
                <a href={eventLink(e)} target="_blank" title="{nameOf(e)}, {titleOf(e.camera)}, {moment(e.start_ms, time.now)}"
                  ><img src={thumbnailUrl(e)} alt="{nameOf(e)}, {titleOf(e.camera)}" loading="lazy" /></a
                >
              {/each}
            </div>
          {/if}
        </div>
      {/if}
    {/if}
    <hr />
    <div class="line">
      <div>
        <h3>Summary of the day</h3>
        <span class="small mute"
          >Once a day: how much was seen{f.events ? " of the same" : ""}{general.values.describe?.server ? ", what was worth knowing" : ""} and whether everything is
          recorded. If it does not come one day, something is wrong.</span
        >
        {#if f.daily}
          <span class="hours">at <input class="input" type="time" aria-label="Time of the summary" bind:value={f.dailyAt} /></span>
        {/if}
      </div>
      <Switch on={f.daily} label="Summary of the day" onchange={(on) => (f.daily = on)} />
    </div>
    {#if f.daily && !f.events}{@render what(f)}{/if}
    <hr />
    <div class="line">
      <div>
        <h3>Programs and cameras</h3>
        <span class="small mute"
          >When a doorbell, an alarm or Home Assistant marks a moment{f.events ? ", on the same cameras and at the same hours" : ""}. A program needs a key, see
          Accounts. What a camera tells itself is chosen in its settings.</span
        >
      </div>
      <Switch on={f.bookmarks} label="Programs and cameras" onchange={(on) => (f.bookmarks = on)} />
    </div>
    {#if f.bookmarks && words.length}
      {@render chips("Which", words.map((w) => [w, w]), f.texts, (w) => (f.texts = toggled(f.texts, w)), "Everything that they tell.")}
    {/if}
    {#if f.bookmarks && !f.events}
      {#if !f.daily}{@render cameras(f)}{/if}
      {@render when(f)}
      {@render rest(f)}
    {/if}
    <hr />
    <div class="line">
      <div>
        <h3>Failures</h3>
        <span class="small mute">When a camera, the whole recording or detection has not worked for two minutes, and when it works again. At any hour.</span>
      </div>
      <Switch on={f.troubles} label="Failures" onchange={(on) => (f.troubles = on)} />
    </div>
    {#if problem}<p class="red" role="alert">{problem}</p>{/if}
    <div class="row">
      {#if editing}
        <button
          class="button first"
          type="button"
          disabled={busy}
          onclick={() => editing && confirm(`Remove ${editing}?`) && run(removeRule(editing), () => (form = undefined))}>Remove</button
        >
      {/if}
      <button class="button" type="button" onclick={() => (form = undefined)}>Cancel</button>
      <button class="button main" type="submit" disabled={busy}>{busy ? "Saving…" : "Save and try"}</button>
    </div>
  </form>
{:else}
  <section class="card">
    <div class="title">
      <h2>Messages</h2>
      <div class="row">
        <button class="button" type="button" onclick={() => start(undefined, formOfAlarm)}>Add alarm</button>
        <button class="button main" type="button" onclick={() => start()}>Add</button>
      </div>
    </div>
    {#if general.messages.length}
      <ul>
        {#each general.messages as r (r.name)}
          {const last = $derived(general.notices.sent[r.name])}
          <li>
            <div class="about">
              <b>{r.name}</b>
              <span class="small mute">{summary(r, titleOf, manyOf)}</span>
              {#if isAboutNothing(r, overview.cameras)}<span class="small red">None of its cameras is in use, so it stays silent. Change it.</span>{/if}
              {#if trial?.name === r.name}
                <span class={["small", trial.failed && "red"]} role="status">{trial.text}</span>
              {:else if last?.error}
                <span class="small red">The last one, {moment(last.time_ms, time.now)}, failed: {last.error}</span>
              {:else if last}
                <span class="small mute">Last sent {moment(last.time_ms, time.now)}</span>
              {/if}
            </div>
            {#if r.daily}
              <button class="button" type="button" disabled={busy} onclick={() => attempt(r.name, sendDay)}>Send summary</button>
            {/if}
            <button class="button" type="button" disabled={busy} onclick={() => attempt(r.name)}>Try</button>
            <button class="button" type="button" onclick={() => start(r)}>Change</button>
            <Switch on={r.enabled ?? true} label="Send to {r.name}" onchange={(on) => run(saveRule(r.name, { enabled: on }))} />
          </li>
        {/each}
      </ul>
    {:else}
      <p class="mute">Nobody is told about anything yet. Add your phone, and it tells you who is at the gate or that a camera stopped.</p>
    {/if}
    {#if problem}<p class="red" role="alert">{problem}</p>{/if}
  </section>
{/if}

<style>
  section,
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 18px;
    max-width: 860px;
    padding: 20px 24px 24px;
  }
  .title,
  .line,
  .two,
  .row,
  ul,
  hr {
    width: 100%;
  }
  .title,
  .line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }
  h3 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }
  hr {
    margin: 0;
    border: 0;
    border-top: 1px solid var(--line);
  }
  .two {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px 24px;
  }
  .field,
  .line > div {
    display: grid;
    align-content: start;
    justify-items: start;
    gap: 6px;
    font-weight: 500;
  }
  .small,
  .unit {
    font-weight: 400;
  }
  .unit,
  .hours {
    display: flex;
    align-items: center;
    gap: 10px;
    font-weight: 400;
  }
  .unit .input {
    width: 90px;
  }
  .hours .input {
    width: 124px;
  }
  .chips,
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .chips .button {
    max-width: 100%;
    height: auto;
    min-height: 44px;
    padding-block: 8px;
    line-height: 1.25;
    white-space: normal;
    overflow-wrap: anywhere;
    text-align: left;
  }
  .row {
    justify-content: flex-end;
  }
  .first {
    margin-right: auto;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 10px;
    padding: 14px 0;
    border-bottom: 1px solid var(--line);
  }
  li:last-child {
    padding-bottom: 0;
    border-bottom: 0;
  }
  .past {
    display: grid;
    gap: 6px;
    width: 100%;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--fill);
  }
  .pictures {
    display: flex;
    gap: 8px;
    margin-top: 4px;
    overflow-x: auto;
  }
  .pictures img {
    display: block;
    width: 84px;
    aspect-ratio: 4 / 3;
    border-radius: 8px;
    object-fit: cover;
  }
  .about {
    display: grid;
    flex: 1 1 260px;
    gap: 2px;
    overflow-wrap: anywhere;
  }
  b {
    font-weight: 500;
  }
  .link {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  @media (max-width: 760px) {
    section,
    form {
      padding: 16px;
    }
    .two {
      grid-template-columns: minmax(0, 1fr);
    }
    .about {
      flex-basis: 100%;
    }
  }
</style>
