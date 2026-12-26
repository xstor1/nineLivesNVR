<script lang="ts">
  /** Drawing where a camera looks for something. */
  import { tick, untrack } from "svelte";
  import { type Area, changes, doubt, finely, forConfig, fromConfig, isRoad, lengthOf, newScale, place, problem, removeCorner, scaleDoubt, snapped } from "./areas.ts";
  import { getAreas, type Overview } from "./api.ts";
  import Header from "./Header.svelte";
  import { mayLeave, menu, nothing } from "./menu.svelte.ts";
  import Icon from "./Icon.svelte";
  import LiveVideo from "./LiveVideo.svelte";
  import { OBJECTS, type ObjectName } from "./events.ts";
  import { changeCamera, sentence } from "./setup.ts";

  interface Props {
    overview: Overview;
    /** From the address. */
    camera?: string;
    onsaved: () => Promise<void>;
  }
  let { overview, camera: wanted, onsaved }: Props = $props();

  const cameras = $derived(overview.cameras.filter((c) => c.detect));
  const camera = $derived(cameras.find((c) => c.name === wanted) ?? cameras[0]);
  const name = $derived(camera?.name);
  const ratio = $derived(camera && camera.width > 0 && camera.height > 0 ? camera.width / camera.height : 16 / 9);

  let areas = $state<Area[]>([]);
  let onlyZones = $state(false);
  let chosen = $state<number>();
  let before = $state("");
  let loaded = $state<string>();
  let failed = $state(false);
  let saving = $state(false);
  let refused = $state("");
  let saved = $state(false);
  let picture = $state<HTMLElement>();
  let attempt = $state(0);

  $effect(() => {
    void attempt;
    if (!name) return;
    const asked = name;
    let active = true;
    [loaded, failed, chosen] = [undefined, false, undefined];
    getAreas(asked).then(
      (found) => {
        if (!active) return;
        areas = fromConfig(found);
        onlyZones = found.only_zones;
        before = JSON.stringify(forConfig(fromConfig(found), found.only_zones));
        loaded = asked;
      },
      () => {
        if (active) failed = true;
      },
    );
    return () => (active = false);
  });

  const lines = $derived(JSON.stringify(forConfig(areas, onlyZones)));
  const changed = $derived(lines !== before);
  const wrong = $derived(problem(areas));
  const current = $derived(chosen === undefined ? undefined : areas[chosen]);
  $effect(() => {
    void lines;
    untrack(() => ([refused, saved] = ["", false]));
  });

  function add(kind: Area["kind"]) {
    areas.push({ kind, name: "", points: [], stay: "", sides: ["", ""], objects: [] });
    chosen = areas.length - 1;
  }
  function remove(index: number) {
    areas.splice(index, 1);
    chosen = undefined;
  }
  function at(event: PointerEvent): [number, number] | undefined {
    const box = picture?.getBoundingClientRect();
    if (!box?.width) return undefined;
    return [snapped((event.clientX - box.left) / box.width), snapped((event.clientY - box.top) / box.height)];
  }
  function draw(event: PointerEvent) {
    const point = at(event);
    // A second finger or the palm is no corner.
    if (current && point && event.isPrimary && event.button === 0) current.points.push(point);
  }
  function drag(event: PointerEvent, index: number) {
    const point = at(event);
    if (!current || !point || !(event.currentTarget as HTMLElement).hasPointerCapture(event.pointerId)) return;
    current.points[index] = point;
  }
  const STEPS: Record<string, [number, number]> = {
    ArrowLeft: [-1, 0],
    ArrowRight: [1, 0],
    ArrowUp: [0, -1],
    ArrowDown: [0, 1],
  };
  function nudge(event: KeyboardEvent, index: number) {
    const point = current?.points[index];
    if (!current || !point) return;
    const step = STEPS[event.key];
    if (step) {
      const by = event.shiftKey ? 0.05 : 0.005;
      current.points[index] = [place(point[0] + step[0] * by), place(point[1] + step[1] * by)];
    } else if (event.key === "Delete" || event.key === "Backspace") {
      removeCorner(current, index);
    } else return;
    event.preventDefault();
  }
  const SIDES = [0, 1] as const;
  /** Where on the picture an end of the measured part is. */
  function endOf(a: Area, side: 0 | 1, end: 0 | 1): [number, number] {
    const [[x0, y0] = [0, 0], [x1, y1] = [0, 0]] = a.points.slice(side, side + 2);
    const t = a.parts?.[side][end] ?? end;
    return [x0 + (x1 - x0) * t, y0 + (y1 - y0) * t];
  }
  const kept = (t: number) => Math.min(1, Math.max(0, t));
  /** It stays on its side of the zone, wherever the finger goes. */
  function slide(event: PointerEvent, side: 0 | 1, end: 0 | 1) {
    const box = picture?.getBoundingClientRect();
    const [a, b] = [current?.points[side], current?.points[side + 1]];
    if (!box?.width || !current?.parts || !a || !b || !(event.currentTarget as HTMLElement).hasPointerCapture(event.pointerId)) return;
    const [dx, dy] = [(b[0] - a[0]) * box.width, (b[1] - a[1]) * box.height];
    const [px, py] = [event.clientX - box.left - a[0] * box.width, event.clientY - box.top - a[1] * box.height];
    current.parts[side][end] = kept((px * dx + py * dy) / Math.max(dx * dx + dy * dy, 1));
  }
  function push(event: KeyboardEvent, side: 0 | 1, end: 0 | 1) {
    const step = STEPS[event.key];
    const part = current?.parts?.[side];
    if (!step || !part) return;
    // Up and right are towards the next corner.
    part[end] = kept(part[end] + (step[0] - step[1]) * (event.shiftKey ? 0.05 : 0.005));
    event.preventDefault();
  }
  function dragScale(event: PointerEvent, index: number) {
    const box = picture?.getBoundingClientRect();
    if (!box?.width || !current?.scale || !(event.currentTarget as HTMLElement).hasPointerCapture(event.pointerId)) return;
    current.scale[index] = [finely((event.clientX - box.left) / box.width), finely((event.clientY - box.top) / box.height)];
  }
  function nudgeScale(event: KeyboardEvent, index: number) {
    const [step, point] = [STEPS[event.key], current?.scale?.[index]];
    if (!step || !point || !current?.scale) return;
    const by = event.shiftKey ? 0.02 : 0.002;
    current.scale[index] = [finely(point[0] + step[0] * by), finely(point[1] + step[1] * by)];
    event.preventDefault();
  }
  function scaled(a: Area) {
    a.scale = a.scale ? undefined : newScale(a.points);
    a.parts = undefined;
    a.sides = ["", ""];
  }
  function partly(a: Area) {
    a.parts = a.parts ? undefined : [
      [0.25, 0.75],
      [0.25, 0.75],
    ];
    a.sides = ["", ""];
  }
  /** For the keyboard: begins in the middle and is moved with the arrows. */
  async function corner() {
    if (!current) return;
    current.points.push([0.5, 0.5]);
    await tick();
    [...(picture?.querySelectorAll<HTMLElement>(".corner:not(.end)") ?? [])].at(-1)?.focus();
  }
  $effect(() => {
    void name;
    menu.unsaved = () => (changed ? "Your changes to the zones have not been saved. Leave them?" : "");
    return () => void (menu.unsaved = nothing);
  });
  function choose(select: HTMLSelectElement) {
    if (mayLeave("#zones")) location.replace(`#zones/${select.value}`);
    else select.value = name ?? "";
  }
  async function save() {
    if (!name || saving) return;
    saving = true;
    refused = "";
    const [asked, sent] = [name, lines];
    try {
      await changeCamera(asked, { detect: changes(JSON.parse(before), forConfig(areas, onlyZones)) });
      if (asked === name) before = sent;
      chosen = undefined;
      await onsaved();
      await tick();
      saved = true;
    } catch (e) {
      refused = sentence(e);
    }
    saving = false;
  }
  function undo() {
    attempt += 1;
  }
  const label = (a: Area, i: number) =>
    a.kind === "zone"
      ? a.name.trim() || "Zone without a name"
      : a.objects.length
        ? `No ${a.objects.map((o) => OBJECTS[o][1].toLowerCase()).join(", ")}`
        : `Ignored area ${areas.slice(0, i + 1).filter((x) => x.kind === "mask" && !x.objects.length).length}`;
  /** What the camera looks for, and what was chosen when it looked for more. */
  const kinds = (a: Area) => (Object.keys(OBJECTS) as ObjectName[]).filter((o) => camera?.detect?.objects.includes(o) || a.objects.includes(o));
  function toggle(a: Area, object: ObjectName) {
    a.objects = a.objects.includes(object) ? a.objects.filter((o) => o !== object) : [...a.objects, object];
  }
  const middle = (points: Area["points"]) => [0, 1].map((i) => points.reduce((s, p) => s + (p[i] ?? 0), 0) / points.length);
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== "Escape" || (e.target instanceof HTMLElement && e.target.closest("dialog, select"))) return;
    if (chosen !== undefined) chosen = undefined;
    else if (!changed) location.hash = "home";
  }}
/>

<Header title="Zones">
  {#snippet detail()}Where to look for events{/snippet}
  {#snippet actions()}
    {#if cameras.length > 1}
      <select
        class="button"
        aria-label="Camera"
        value={name}
        onchange={(e) => choose(e.currentTarget)}
      >
        {#each cameras as c (c.name)}<option value={c.name}>{c.title}</option>{/each}
      </select>
    {/if}
  {/snippet}
</Header>

{#if !camera}
  <p class="mute empty">No camera is analysed, so there is nothing to draw.</p>
{:else if loaded !== name}
  <div class="empty">
    <p class="mute">{failed ? "The zones cannot be read right now." : "Loading…"}</p>
    {#if failed}<button class="button" type="button" onclick={() => (attempt += 1)}>Try again</button>{/if}
  </div>
{:else}
  <div class="page">
    <!-- Corners can also be moved with the keyboard, see `nudge`. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class={["picture", current && "drawing"]} style:--ratio={ratio} bind:this={picture} onpointerdown={draw}>
      <LiveVideo camera={camera.name} {ratio} />
      <svg viewBox="0 0 1 1" preserveAspectRatio="none" aria-hidden="true">
        {#each areas as a, i (i)}
          {const corners = $derived(a.points.map((p) => p.join()).join(" "))}
          <polygon class="under" points={corners} />
          <polygon class={[a.kind, i === chosen && "chosen"]} points={corners} />
        {/each}
        {#if current?.scale}
          <polygon class="scale" points={current.scale.map((p) => p.join()).join(" ")} />
        {:else if current?.parts && isRoad(current.points)}
          {const area = $derived(current)}
          {#each SIDES as side (side)}
            <polyline class="measured" points={[endOf(area, side, 0), endOf(area, side, 1)].map((p) => p.join()).join(" ")} />
          {/each}
        {/if}
      </svg>
      {#each areas as a, i (i)}
        {#if a.points.length > 2}
          {const [x = 0, y = 0] = $derived(middle(a.points))}
          <span class="name small" style:left="{x * 100}%" style:top="{y * 100}%">{label(a, i)}</span>
        {/if}
      {/each}
      {#if current?.scale}
        {const corners = $derived(current.scale)}
        {#each ["A", "B"] as side, i (side)}
          {const [x = 0, y = 0] = $derived(middle(corners.slice(i, i + 2)))}
          <span class="name side small" style:left="{x * 100}%" style:top="{y * 100}%">{side}</span>
        {/each}
      {:else if current?.kind === "zone" && current.points.length === 4}
        {#each ["A", "B"] as side, i (side)}
          {const [x = 0, y = 0] = $derived(middle([endOf(current, SIDES[i] ?? 0, 0), endOf(current, SIDES[i] ?? 0, 1)]))}
          <span class="name side small" style:left="{x * 100}%" style:top="{y * 100}%">{side}</span>
        {/each}
      {/if}
      {#if current}
        {#each current.points as [x, y], i (i)}
          <button
            class="corner"
            type="button"
            style:left="{x * 100}%"
            style:top="{y * 100}%"
            aria-label="Corner {i + 1}. Arrow keys move it, Delete removes it."
            onpointerdown={(e) => {
              e.stopPropagation();
              e.currentTarget.setPointerCapture(e.pointerId);
            }}
            onpointermove={(e) => drag(e, i)}
            onkeydown={(e) => nudge(e, i)}
          ></button>
        {/each}
        {#each current.scale ?? [] as [x, y], i (i)}
          <button
            class="corner end"
            type="button"
            style:left="{x * 100}%"
            style:top="{y * 100}%"
            aria-label="Corner {i + 1} of the scale. Arrow keys move it."
            onpointerdown={(e) => {
              e.stopPropagation();
              e.currentTarget.setPointerCapture(e.pointerId);
            }}
            onpointermove={(e) => dragScale(e, i)}
            onkeydown={(e) => nudgeScale(e, i)}
          ></button>
        {/each}
        {#if !current.scale && current.parts && isRoad(current.points)}
          {const area = $derived(current)}
          {#each SIDES as side (side)}
            {#each SIDES as end (end)}
              {const [x, y] = $derived(endOf(area, side, end))}
              <button
                class="corner end"
                type="button"
                style:left="{x * 100}%"
                style:top="{y * 100}%"
                aria-label="{end ? "End" : "Beginning"} of the measured part of {side ? "B" : "A"}. Arrow keys move it."
                onpointerdown={(e) => {
                  e.stopPropagation();
                  e.currentTarget.setPointerCapture(e.pointerId);
                }}
                onpointermove={(e) => slide(e, side, end)}
                onkeydown={(e) => push(e, side, end)}
              ></button>
            {/each}
          {/each}
        {/if}
      {/if}
    </div>

    <aside class="card">
      {#if areas.length}
        <ul>
          {#each areas as a, i (i)}
            <li class={{ chosen: i === chosen }}>
              {#if i === chosen && a.kind === "zone"}
                <!-- svelte-ignore a11y_autofocus -->
                <input class="input" aria-label="Name of the zone" placeholder="Name, such as Driveway" autofocus bind:value={a.name} />
              {:else}
                <button class="pick" type="button" aria-pressed={i === chosen} onclick={() => (chosen = i)}>{label(a, i)}</button>
              {/if}
              <button class="button icon" type="button" aria-label="Remove {label(a, i)}" title="Remove" onclick={() => remove(i)}>
                <Icon name="close" />
              </button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if current}
        <p class="small mute">
          {current.points.length < 3
            ? "Click on the picture to set the corners, at least three."
            : "Click to add another corner, or drag one to move it."}
        </p>
        <div class="row">
          <button class="button" type="button" disabled={!current.points.length} onclick={() => current?.points.pop()}
            >Undo corner</button
          >
          <button class="button" type="button" onclick={corner}>Add corner</button>
          <button class="button main" type="button" onclick={() => (chosen = undefined)}>Done</button>
        </div>
        {#if current.kind === "zone"}
          <label class="stay small"
            >Counts after <input class="input" inputmode="decimal" placeholder="0" bind:value={current.stay} /> seconds in it</label
          >
          {#if current.scale}
            {const area = $derived(current)}
            {const wrongBy = $derived(scaleDoubt(area))}
            <div class="speed">
              <p class="small mute">
                Drag the black marks to the corners of a rectangle on the ground that you have measured, such as a parking space, and enter how long <em>A</em> and
                <em>B</em> are. Speed follows this scale, whatever shape the zone has.
              </p>
              <div class="row">
                {#each ["A", "B"] as side, i (side)}
                  <label class="stay small">{side} <input class="input" inputmode="decimal" aria-label="Side {side} of the scale in metres" bind:value={area.sides[i]} /> m</label>
                {/each}
              </div>
              {#if wrongBy > 1}
                <p class="small red">
                  {wrongBy === Infinity
                    ? "By this scale a part of the zone is above the horizon. Check the marks, or make the zone smaller."
                    : "At the edge of the zone this scale says nothing. Take a longer one, or make the zone smaller."}
                </p>
              {:else if wrongBy > 0.15}
                <p class="small red">
                  Marks that are a hair beside their place make the speed wrong by about {Math.ceil(wrongBy * 100)} % where the zone is furthest from the scale. A longer scale, or a
                  smaller zone, is better.
                </p>
              {/if}
              <button class="link small" type="button" onclick={() => scaled(area)}>Remove the scale</button>
            </div>
          {:else if current.points.length === 4 || current.sides.some(Boolean)}
            <div class="speed">
              <p class="small mute">
                {current.parts
                  ? "Drag the black marks to both ends of what you have measured, one piece along A and one along B, and enter how long it is. The rest is worked out."
                  : "To measure how fast cars drive here, let the corners be a rectangle on the road, and enter how long its sides are."}
              </p>
              <div class="row">
                {#each ["A", "B"] as side, i (side)}
                  <label class="stay small">{side} <input class="input" inputmode="decimal" aria-label="Side {side} in metres" bind:value={current.sides[i]} /> m</label>
                {/each}
              </div>
              {#if current.parts && isRoad(current.points)}
                {const area = $derived(current)}
                {const [a, b] = $derived([lengthOf(area, 0), lengthOf(area, 1)])}
                {const wrongBy = $derived(Math.ceil(Math.max(...SIDES.map((s) => doubt(area.points, s, area.parts?.[s] ?? [0, 1]))) * 100))}
                {#if a > 0 && b > 0 && Number.isFinite(a * b)}<p class="small">The whole sides are then {a.toFixed(1)} m and {b.toFixed(1)} m.</p>{/if}
                {#if wrongBy > 8}
                  <p class="small red">
                    A piece is very short in the picture. A mark that is a hair beside it makes the speed wrong by {wrongBy > 50 ? "more than 50" : wrongBy} %. Take a longer piece, or
                    one closer to the camera.
                  </p>
                {/if}
              {/if}
              {#if current.points.length === 4}
                {const area = $derived(current)}
                <button class="link small" type="button" onclick={() => partly(area)}>{area.parts ? "Enter the whole sides instead" : "Measure only a piece of each side"}</button>
              {/if}
              {#if current.points.length > 2}
                {const area = $derived(current)}
                <button class="link small" type="button" onclick={() => scaled(area)}>Use a scale in the picture instead</button>
              {/if}
            </div>
          {:else}
            {const area = $derived(current)}
            <div class="speed">
              <p class="small mute">A zone can also measure how fast cars drive: with a scale, which is a rectangle on the ground that you have measured.</p>
              <button class="button" type="button" disabled={area.points.length < 3} onclick={() => scaled(area)}>Add a scale</button>
            </div>
          {/if}
        {:else}
          {const area = $derived(current)}
          <div class="kinds" role="group" aria-label="What is ignored here">
            <p class="small mute">
              {area.objects.length
                ? "Only this is ignored here. Everything else is still found."
                : "Everything is ignored here, motion as well. Choose what is never here to ignore only that."}
            </p>
            <div class="row">
              {#each kinds(area) as object (object)}
                {const on = $derived(area.objects.includes(object))}
                <button class={["button", on && "main"]} type="button" aria-pressed={on} onclick={() => toggle(area, object)}
                  >{OBJECTS[object][1]}</button
                >
              {/each}
            </div>
          </div>
        {/if}
      {:else}
        <div class="row">
          <button class="button" type="button" onclick={() => add("zone")}>Add a zone</button>
          <button class="button" type="button" onclick={() => add("mask")}>Ignore an area</button>
        </div>
        <p class="small mute">
          Zones are names to search and filter by. In ignored areas nothing is looked for. What counts is where a person or
          a car touches the ground.
        </p>
      {/if}
      {#if areas.some((a) => a.kind === "zone")}
        <label><input type="checkbox" bind:checked={onlyZones} /> Only report what was in a zone</label>
      {/if}
      {#if changed}
        {#if wrong || refused}<p class="small red" role="alert">{wrong ?? refused}</p>{/if}
        <div class="row">
          <button class="button" type="button" disabled={saving} onclick={undo}>Discard</button>
          <button class="button main" type="button" disabled={saving || Boolean(wrong)} onclick={save}
            >{saving ? "Saving…" : "Save"}</button
          >
        </div>
      {:else if saved}
        <p class="small mute" role="status">Saved. Detection starts again with it in a few seconds.</p>
      {/if}
    </aside>

  </div>
{/if}

<style>
  .page {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    align-items: start;
    gap: 16px;
  }
  .picture {
    position: relative;
    width: min(100%, (100dvh - 130px) * var(--ratio));
    aspect-ratio: var(--ratio);
    margin: 0 auto;
    border-radius: 16px;
    background: #111113;
    overflow: hidden;
    user-select: none;
  }
  .drawing {
    cursor: crosshair;
    touch-action: none;
  }
  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }
  polygon {
    fill: rgb(255 255 255 / 0.12);
    stroke: #fff;
    stroke-width: 2px;
    vector-effect: non-scaling-stroke;
  }
  /* Visible on snow as well as at night. */
  .under {
    fill: none;
    stroke: rgb(0 0 0 / 0.6);
    stroke-width: 5px;
  }
  .mask {
    fill: rgb(0 0 0 / 0.6);
    stroke-dasharray: 6 5;
  }
  .zone.chosen {
    fill: rgb(255 255 255 / 0.28);
  }
  .name {
    position: absolute;
    padding: 2px 8px;
    border-radius: 6px;
    background: rgb(0 0 0 / 0.72);
    color: #fff;
    white-space: nowrap;
    transform: translate(-50%, -50%);
    pointer-events: none;
  }
  .corner {
    position: absolute;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 0;
    background: none;
    transform: translate(-50%, -50%);
    cursor: grab;
    touch-action: none;
  }
  .corner::before {
    content: "";
    position: absolute;
    inset: 9px;
    border: 2px solid #18181a;
    border-radius: 50%;
    background: #fff;
  }
  .corner:focus-visible {
    outline: 2px solid #fff;
    outline-offset: -4px;
    border-radius: 50%;
  }
  .end::before {
    inset: 10px;
    border: 2px solid #fff;
    border-radius: 3px;
    background: #18181a;
  }
  aside {
    display: grid;
    gap: 14px;
    padding: 16px;
  }
  ul {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .pick {
    flex: 1;
    min-width: 0;
    height: 44px;
    padding: 0 12px;
    border: 0;
    border-radius: 12px;
    background: none;
    font-weight: 500;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }
  .pick:hover,
  .pick[aria-pressed="true"] {
    background: var(--fill);
  }
  .side {
    background: #fff;
    color: #18181a;
    font-weight: 600;
  }
  .speed {
    display: grid;
    gap: 6px;
  }
  .speed .row {
    gap: 6px 18px;
  }
  .speed p {
    margin: 0;
  }
  .speed .link,
  .speed > .button {
    justify-self: start;
  }
  .scale {
    fill: rgb(24 24 26 / 0.25);
    stroke-dasharray: none;
  }
  .measured {
    fill: none;
    stroke: #fff;
    stroke-width: 6px;
    vector-effect: non-scaling-stroke;
  }
  .kinds {
    display: grid;
    gap: 10px;
  }
  .kinds p {
    margin: 0;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  label {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 32px;
    cursor: pointer;
  }
  input[type="checkbox"] {
    width: 18px;
    height: 18px;
    margin: 0;
    accent-color: var(--ink);
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: 14px;
    padding: 72px 16px;
    text-align: center;
  }
  @media (max-width: 1180px) {
    .page {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .stay {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .stay input {
    width: 72px;
  }
</style>
