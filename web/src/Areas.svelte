<script lang="ts">
  /** Drawing where a camera looks for something. The recorder reads it from its file. */
  import { tick, untrack } from "svelte";
  import { type Area, fromConfig, place, problem, snapped, toToml } from "./areas.ts";
  import { getAreas, type Overview } from "./api.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import LiveVideo from "./LiveVideo.svelte";

  interface Props {
    overview: Overview;
    /** From the address. */
    camera?: string;
    onlogout?: () => void;
  }
  let { overview, camera: wanted, onlogout }: Props = $props();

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
  let copied = $state(false);
  let picture = $state<HTMLElement>();
  let text = $state<HTMLElement>();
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
        before = toToml(fromConfig(found), found.only_zones);
        loaded = asked;
      },
      () => {
        if (active) failed = true;
      },
    );
    return () => (active = false);
  });

  const lines = $derived(toToml(areas, onlyZones));
  const changed = $derived(lines !== before);
  const wrong = $derived(problem(areas));
  const current = $derived(chosen === undefined ? undefined : areas[chosen]);
  $effect(() => {
    void lines;
    untrack(() => (copied = false));
  });

  function add(kind: Area["kind"]) {
    areas.push({ kind, name: "", points: [] });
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
      current.points.splice(index, 1);
    } else return;
    event.preventDefault();
  }
  /** For the keyboard: begins in the middle and is moved with the arrows. */
  async function corner() {
    if (!current) return;
    current.points.push([0.5, 0.5]);
    await tick();
    [...(picture?.querySelectorAll<HTMLElement>(".corner") ?? [])].at(-1)?.focus();
  }
  const mayLeave = () => !changed || confirm("Your changes to the zones have not been copied. Leave them?");
  function choose(select: HTMLSelectElement) {
    if (mayLeave()) location.replace(`#zones/${select.value}`);
    else select.value = name ?? "";
  }
  async function copy() {
    try {
      await navigator.clipboard.writeText(lines);
      copied = true;
    } catch {
      // Only allowed with https or on the same computer, so make it easy by hand.
      if (text) getSelection()?.selectAllChildren(text);
    }
  }
  const label = (a: Area, i: number) =>
    a.kind === "zone" ? a.name.trim() || "Zone without a name" : `Ignored area ${areas.slice(0, i + 1).filter((x) => x.kind === "mask").length}`;
  const middle = (points: Area["points"]) => [0, 1].map((i) => points.reduce((s, p) => s + (p[i] ?? 0), 0) / points.length);
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== "Escape" || (e.target instanceof HTMLElement && e.target.closest("dialog, select"))) return;
    if (chosen !== undefined) chosen = undefined;
    else if (!changed) location.hash = "home";
  }}
/>

<Header title="Zones" {onlogout}>
  {#snippet lead()}
    <a class="button icon" href="#home" onclick={(e) => mayLeave() || e.preventDefault()} aria-label="Back to all cameras" title="Back to all cameras"><Icon name="back" /></a>
  {/snippet}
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
      </svg>
      {#each areas as a, i (i)}
        {#if a.points.length > 2}
          {const [x = 0, y = 0] = $derived(middle(a.points))}
          <span class="name small" style:left="{x * 100}%" style:top="{y * 100}%">{label(a, i)}</span>
        {/if}
      {/each}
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
    </aside>

    {#if changed}
      <section class="card">
        <h2>Use it</h2>
        {#if wrong}
          <p class="mute">{wrong}</p>
        {:else}
          <p class="mute">
            This page does not change the settings. Put these lines into <code>nvr.toml</code>, under
            <code>[camera.detect]</code> of the camera <code>{camera.name}</code>, in place of those with the same names. If there
            is no such section yet, write that line above them. Then restart
            the analysis and this web server. Recording goes on meanwhile.
          </p>
          <pre bind:this={text}>{lines}</pre>
          <div class="row">
            <button class="button main" type="button" onclick={copy}>{copied ? "Copied" : "Copy"}</button>
          </div>
        {/if}
      </section>
    {/if}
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
  aside,
  section {
    display: grid;
    gap: 14px;
    padding: 16px;
  }
  section {
    grid-column: 1 / -1;
    padding: 20px 24px;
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
  pre {
    margin: 0;
    padding: 14px 16px;
    border-radius: 12px;
    background: var(--fill);
    font-size: 13px;
    line-height: 20px;
    overflow-x: auto;
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: 14px;
    padding: 72px 16px;
    text-align: center;
  }
  @media (max-width: 960px) {
    .page {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
