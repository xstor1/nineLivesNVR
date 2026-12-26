<script lang="ts">
  /** What the list of events shows. Every change goes into the address. */
  import type { Overview } from "./api.ts";
  import {
    type Choice,
    choiceAddress,
    cutTo,
    dateText,
    hoursText,
    kindsOf,
    lastNight,
    type ObjectName,
    parseChoice,
    parseDay,
    timeText,
    zonesBefore,
  } from "./events.ts";
  import { time } from "./now.svelte.ts";
  import { getKnown, type Person } from "./people.ts";
  import { dayName, startOfDay } from "./time.ts";

  let { overview, choice }: { overview: Overview; choice: Choice } = $props();

  const LENGTHS = [5, 10, 30, 60, 300];
  const SPEEDS = [20, 30, 40, 50, 60, 80, 100];
  const now = $derived(time.now);
  let open = $state<"cameras" | "time">();
  /** On a phone the rest is only shown when it is wanted. */
  let more = $state(false);
  let box = $state<HTMLElement>();

  const zones = $derived([
    ...new Set(
      overview.cameras
        .filter((c) => !choice.cameras.length || choice.cameras.includes(c.name))
        .flatMap((c) => c.detect?.zones ?? []),
    ),
  ]);
  const before = $derived(choice.zone ? [...new Set([...zonesBefore(overview.cameras, [choice.zone]), ...(choice.from ? [choice.from] : [])])] : []);
  const groups = $derived([...new Set(overview.cameras.flatMap((c) => c.groups))]);
  const members = (group: string) => overview.cameras.filter((c) => c.groups.includes(group)).map((c) => c.name);
  const camerasText = $derived.by(() => {
    const [first, second] = choice.cameras;
    if (!first) return "All cameras";
    if (!second) return overview.cameras.find((c) => c.name === first)?.title ?? first;
    const same = groups.find((g) => [...members(g)].sort().join() === [...choice.cameras].sort().join());
    return same ?? `${choice.cameras.length} cameras`;
  });
  const faces = $derived(overview.analyzer?.faces ?? false);
  const pets = $derived(overview.analyzer?.pets ?? false);
  const plates = $derived(overview.analyzer?.plates ?? false);
  const speeds = $derived(overview.cameras.some((c) => c.detect?.speeds));
  let people = $state.raw<Person[]>([]);
  $effect(() => {
    if (faces || pets || choice.person) getKnown().then((k) => (people = k.people), () => {});
  });
  const cut = $derived(cutTo(choice));
  const timed = $derived(choice.day !== undefined || choice.hours !== undefined || choice.during !== undefined);
  const count = $derived(
    [choice.cameras.length, timed, choice.zone, choice.from, choice.long, choice.fast, choice.sure, choice.person, choice.plate].filter(Boolean).length,
  );

  const choose = (change: Partial<Choice>) => {
    const next = { ...choice, ...change };
    if ("day" in change || "hours" in change) next.during = undefined;
    // A zone that none of the cameras has would hide everything.
    const known = overview.cameras.some(
      (c) => (!next.cameras.length || next.cameras.includes(c.name)) && c.detect?.zones.includes(next.zone ?? ""),
    );
    location.replace(`#events${choiceAddress(known || !change.cameras ? next : { ...next, zone: undefined, from: undefined })}`);
  };

  function toggle(name: ObjectName) {
    const on = choice.objects.includes(name);
    choose({ objects: on ? choice.objects.filter((o) => o !== name) : [...choice.objects, name] });
  }
  function toggleCameras(names: string[]) {
    const on = names.every((n) => choice.cameras.includes(n));
    const rest = choice.cameras.filter((n) => !names.includes(n));
    choose({ cameras: on ? rest : [...rest, ...names] });
  }

  const QUICK = $derived<[string, Pick<Choice, "day" | "until" | "hours">][]>([
    ["Any time", { day: undefined, until: undefined, hours: undefined }],
    ["Today", { day: startOfDay(now), until: undefined, hours: undefined }],
    ["Yesterday", { day: startOfDay(now, -1), until: undefined, hours: undefined }],
    ["Last night", lastNight(now)],
    ["Last 7 days", { day: startOfDay(now, -6), until: startOfDay(now), hours: undefined }],
  ]);
  const same = (a: Pick<Choice, "day" | "until" | "hours">) => timeText({ ...choice, ...a }, now) === timeText(choice, now);

  /** Fields answer to every key, also in the middle of a year. */
  function setDay(which: "day" | "until", field: HTMLInputElement) {
    const ms = parseDay(field.value);
    if (ms === undefined && field.value) return;
    const [day, until] = which === "day" ? [ms, choice.until ?? choice.day] : [choice.day ?? ms, ms];
    if (day === undefined) return choose({ day: undefined, until: undefined });
    const last = until !== undefined && until > day ? until : undefined;
    choose({ day: which === "until" && ms !== undefined ? Math.min(day, ms) : day, until: last });
  }
  function setHours(form: HTMLElement) {
    const [from, to] = [...form.querySelectorAll<HTMLInputElement>("input[type=time]")].map((i) => i.value);
    if (!from && !to) choose({ hours: undefined });
    else if (from && to) choose({ hours: parseChoice(`hours=${from}-${to}`).hours });
  }
</script>

<svelte:window
  onkeydowncapture={(e) => {
    if (e.key !== "Escape" || !open) return;
    e.preventDefault();
    open = undefined;
  }}
  onpointerdown={(e) => {
    if (open && !box?.contains(e.target as Node)) open = undefined;
  }}
/>

<div class="filters">
  <div class="objects" role="group" aria-label="What to show">
    {#each kindsOf(overview, choice.objects) as [name, many] (name)}
      <button
        class={["button", choice.objects.includes(name) && "main"]}
        type="button"
        aria-pressed={choice.objects.includes(name)}
        onclick={() => toggle(name)}>{many}</button
      >
    {/each}
  </div>
  <button class={["button", "phone", count && "main"]} type="button" aria-expanded={more} onclick={() => (more = !more)}>
    {more ? "Hide filters" : "More filters"}{count ? ` (${count})` : ""}
  </button>
  <div class={["rest", !more && "closed"]} bind:this={box}>
    <div class="drop">
      <button
        class={["button", choice.cameras.length && "main"]}
        type="button"
        aria-expanded={open === "cameras"}
        onclick={() => (open = open === "cameras" ? undefined : "cameras")}><span>{camerasText}</span></button
      >
      {#if open === "cameras"}
        <div class="card pop list" role="group" aria-label="Cameras">
          <label><input type="checkbox" checked={!choice.cameras.length} onchange={() => choose({ cameras: [] })} />All cameras</label>
          {#each groups as group (group)}
            {const names = $derived(members(group))}
            <label class="group">
              <input type="checkbox" checked={names.every((n) => choice.cameras.includes(n))} onchange={() => toggleCameras(names)} />
              {group}<span class="mute small">{names.length}</span>
            </label>
          {/each}
          <hr />
          {#each overview.cameras as c (c.name)}
            <label>
              <input type="checkbox" checked={choice.cameras.includes(c.name)} onchange={() => toggleCameras([c.name])} />{c.title}
            </label>
          {/each}
        </div>
      {/if}
    </div>
    <div class="drop">
      <button
        class={["button", timed && "main"]}
        type="button"
        aria-expanded={open === "time"}
        onclick={() => (open = open === "time" ? undefined : "time")}><span>{timeText(choice, now) || "Any time"}</span></button
      >
      {#if open === "time"}
        <div class="card pop time" role="group" aria-label="Time">
          <div class="quick">
            {#each QUICK as [title, part] (title)}
              <button class={["button", same(part) && "main"]} type="button" onclick={() => choose(part)}>{title}</button>
            {/each}
          </div>
          <div class="fields">
            <label
              >From<input
                class="input"
                type="date"
                max={dateText(now)}
                value={choice.day === undefined ? "" : dateText(choice.day)}
                onchange={(e) => setDay("day", e.currentTarget)}
              /></label
            >
            <label
              >To<input
                class="input"
                type="date"
                max={dateText(now)}
                value={choice.day === undefined ? "" : dateText(choice.until ?? choice.day)}
                onchange={(e) => setDay("until", e.currentTarget)}
              /></label
            >
          </div>
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="fields" onchange={(e) => setHours(e.currentTarget)}>
            <label>Only between<input class="input" type="time" value={choice.hours ? hoursText(choice.hours[0]) : ""} /></label>
            <label>and<input class="input" type="time" value={choice.hours ? hoursText(choice.hours[1]) : ""} /></label>
          </div>
          {#if choice.hours}
            <p class="small mute">
              {choice.hours[1] < choice.hours[0] ? "A night belongs to the day it begins." : ""}
              {choice.day === undefined ? "Without days, the last 31 are searched." : ""}
              {cut === undefined ? "" : `With hours, only the days since ${dayName(cut, now)} are searched.`}
              <button type="button" onclick={() => choose({ hours: undefined })}>Any hour</button>
            </p>
          {/if}
        </div>
      {/if}
    </div>
    {#if zones.length}
      <select
        class={["button", choice.zone && "main"]}
        aria-label="Zone"
        value={choice.zone ?? ""}
        onchange={(e) => choose({ zone: e.currentTarget.value || undefined, from: undefined })}
      >
        <option value="">All zones</option>
        {#each zones as zone (zone)}<option value={zone}>{zone}</option>{/each}
      </select>
      {#if before.length}
        <select
          class={["button", choice.from && "main"]}
          aria-label="Coming from"
          value={choice.from ?? ""}
          onchange={(e) => choose({ from: e.currentTarget.value || undefined })}
        >
          <option value="">From anywhere</option>
          {#each before as zone (zone)}<option value={zone}>From {zone}</option>{/each}
        </select>
      {/if}
    {/if}
    <select
      class={["button", choice.long && "main"]}
      aria-label="Length"
      value={choice.long ?? 0}
      onchange={(e) => choose({ long: Number(e.currentTarget.value) || undefined })}
    >
      <option value={0}>Any length</option>
      {#each [...new Set([...LENGTHS, ...(choice.long ? [choice.long] : [])])].sort((a, b) => a - b) as s (s)}
        <option value={s}>{s < 60 ? `${s} s` : `${s / 60} min`} or longer</option>
      {/each}
    </select>
    {#if speeds || choice.fast}
      <select
        class={["button", choice.fast && "main"]}
        aria-label="Speed"
        value={choice.fast ?? 0}
        onchange={(e) => choose({ fast: Number(e.currentTarget.value) || undefined })}
      >
        <option value={0}>Any speed</option>
        {#each [...new Set([...SPEEDS, ...(choice.fast ? [choice.fast] : [])])].sort((a, b) => a - b) as s (s)}
          <option value={s}>{s} km/h or faster</option>
        {/each}
      </select>
    {/if}
    {#if faces || pets || choice.person}
      <select
        class={["button", choice.person && "main"]}
        aria-label="Who it was"
        value={choice.person ?? ""}
        onchange={(e) => choose({ person: e.currentTarget.value || undefined })}
      >
        <option value="">Anybody</option>
        {#each people as p (p.id)}<option value={String(p.id)}>{p.name}</option>{/each}
        <option value="unknown">{pets && faces ? "Unknown faces and pets" : pets ? "Unknown pets" : "Unknown faces"}</option>
      </select>
    {/if}
    {#if plates || choice.plate}
      <input
        class="button plate"
        type="search"
        aria-label="Number plate"
        placeholder="Number plate"
        autocomplete="off"
        maxlength="16"
        value={choice.plate ?? ""}
        onchange={(e) => choose({ plate: e.currentTarget.value.trim() || undefined })}
      />
    {/if}
    {#if overview.analyzer?.describe != null || choice.sure}
      <button
        class={["button", choice.sure && "main"]}
        type="button"
        aria-pressed={choice.sure ?? false}
        onclick={() => choose({ sure: choice.sure ? undefined : true })}>Hide doubtful</button
      >
    {/if}
    {#if choiceAddress(choice)}<a class="button" href="#events">Show all</a>{/if}
  </div>
</div>

<style>
  .filters,
  .objects,
  .rest {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .filters {
    justify-content: space-between;
    gap: 12px;
  }
  .phone {
    display: none;
  }
  select.button {
    max-width: 200px;
    text-overflow: ellipsis;
  }
  .plate {
    width: 142px;
    cursor: text;
  }
  .plate::placeholder {
    color: var(--mute);
    opacity: 1;
  }
  .drop {
    position: relative;
  }
  .drop > .button {
    max-width: 280px;
  }
  .drop span {
    max-width: 100%;
    overflow: hidden;
    line-height: 20px;
    text-overflow: ellipsis;
  }
  .pop {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 5;
    display: grid;
    gap: 14px;
    width: 348px;
    padding: 16px;
    box-shadow: var(--shadow);
  }
  .list {
    gap: 0;
    width: 268px;
    max-height: min(480px, 70dvh);
    padding: 8px;
    overflow-y: auto;
  }
  .list label {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 4px 10px;
    border-radius: 8px;
    cursor: pointer;
  }
  .list label:hover {
    background: var(--fill);
  }
  .list .small {
    margin-left: auto;
  }
  input[type="checkbox"] {
    flex: none;
    width: 18px;
    height: 18px;
    margin: 0;
    accent-color: var(--ink);
  }
  hr {
    width: calc(100% - 20px);
    margin: 6px 10px;
    border: 0;
    border-top: 1px solid var(--line);
  }
  .quick {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .quick .button {
    height: 36px;
    padding: 0 11px;
    border-radius: 10px;
    font-size: 13px;
  }
  .fields {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }
  .fields label {
    display: grid;
    gap: 5px;
    font-size: 13px;
    font-weight: 500;
  }
  .fields .input {
    min-width: 0;
    padding: 0 10px;
    font-size: 15px;
  }
  .time p button {
    padding: 0;
    border: 0;
    background: none;
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }
  @media (max-width: 760px) {
    .phone {
      display: inline-grid;
    }
    .objects {
      flex-wrap: nowrap;
      margin: 0 -16px;
      padding: 2px 16px;
      overflow-x: auto;
    }
    .objects > * {
      flex: none;
    }
    .filters > .phone {
      width: 100%;
    }
    .rest {
      position: relative;
      width: 100%;
    }
    .rest.closed {
      display: none;
    }
    .rest > * {
      flex: 1 0 140px;
      min-width: 0;
    }
    .drop {
      position: static;
    }
    .drop > .button {
      width: 100%;
      max-width: none;
    }
    .pop {
      top: 52px;
      right: 0;
      width: auto;
    }
    .fields .input {
      font-size: 16px;
    }
  }
</style>
