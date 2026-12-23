<script lang="ts">
  /** Turns a camera while a button is held, over its live picture. */
  import { getPresets, turn, type Turn } from "./api.ts";
  import Icon, { type IconName } from "./Icon.svelte";

  let { camera }: { camera: string } = $props();

  /** The camera stops after two seconds without an order. */
  const AGAIN = 1000;
  const FAST = 0.6;
  type Move = { pan?: number; tilt?: number; zoom?: number };
  const WAYS: [name: string, icon: IconName, place: string, move: Move][] = [
    ["Up", "up", "2 / 1", { tilt: FAST }],
    ["Left", "back", "1 / 2", { pan: -FAST }],
    ["Right", "next", "3 / 2", { pan: FAST }],
    ["Down", "down", "2 / 3", { tilt: -FAST }],
  ];
  const ZOOMS: [name: string, icon: IconName, move: Move][] = [
    ["Zoom out", "minus", { zoom: -FAST }],
    ["Zoom in", "plus", { zoom: FAST }],
  ];

  let held = $state<string>();
  let problem = $state("");
  let presets = $state.raw<{ token: string; name: string }[]>([]);
  let name = $state("");
  let naming = $state(false);

  let unanswered = 0;
  async function send(order: Turn) {
    unanswered += 1;
    try {
      await turn(camera, order);
      problem = "";
    } catch {
      problem = "The camera does not turn. Trying again may help.";
    }
    unanswered -= 1;
  }
  const load = () => getPresets(camera).then((p) => (presets = p), () => (problem = "The camera does not answer."));
  $effect(() => {
    void camera;
    void load();
  });

  let timer: ReturnType<typeof setInterval> | undefined;
  function begin(what: string, move: Move) {
    if (held === what) return;
    clearInterval(timer);
    held = what;
    void send({ move });
    // A slow camera gets no more orders than it can follow.
    timer = setInterval(() => unanswered || send({ move }), AGAIN);
  }
  function end() {
    if (held === undefined) return;
    clearInterval(timer);
    held = undefined;
    void send("stop");
  }
  $effect(() => end);

  const holding = (what: string, move: Move) => ({
    onpointerdown: (e: PointerEvent & { currentTarget: HTMLElement }) => {
      if (e.button) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      begin(what, move);
    },
    onpointerup: end,
    onpointercancel: end,
    onlostpointercapture: end,
    onblur: end,
    oncontextmenu: (e: Event) => e.preventDefault(),
    onkeydown: (e: KeyboardEvent) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      e.stopPropagation();
      begin(what, move);
    },
    onkeyup: end,
  });

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!name.trim()) return;
    await send({ save: name.trim() });
    if (problem) return;
    [name, naming] = ["", false];
    await load();
  }
</script>

<svelte:window onblur={end} />

<div class="turning" role="group" aria-label="Turn the camera">
  <div class="pad">
    {#each WAYS as [what, icon, place, move] (what)}
      <button class={{ held: held === what }} type="button" aria-label={what} title={what} style:grid-area={place.split(" / ").reverse().join(" / ")} {...holding(what, move)}>
        <Icon name={icon} />
      </button>
    {/each}
  </div>
  <div class="zoom">
    {#each ZOOMS as [what, icon, move] (what)}
      <button class={{ held: held === what }} type="button" aria-label={what} title={what} {...holding(what, move)}><Icon name={icon} /></button>
    {/each}
  </div>
  {#if naming}
    <form onsubmit={save}>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        class="input"
        aria-label="Name of this position"
        placeholder="Name, such as Gate"
        maxlength="60"
        autofocus
        bind:value={name}
        onkeydown={(e) => {
          e.stopPropagation();
          if (e.key === "Escape") naming = false;
        }}
      />
      <button class="button main" type="submit">Save</button>
    </form>
  {:else}
    <select
      class="button"
      aria-label="Go to a position"
      value=""
      onchange={(e) => {
        const wanted = e.currentTarget.value;
        e.currentTarget.value = "";
        if (wanted === "+") naming = true;
        else if (wanted) void send({ preset: wanted.slice(1) });
      }}
    >
      <option value="" disabled>Positions</option>
      {#each presets as p (p.token)}<option value={`=${p.token}`}>{p.name}</option>{/each}
      <option value="+">Save this position…</option>
    </select>
  {/if}
  {#if problem}<p class="small" role="alert">{problem}</p>{/if}
</div>

<style>
  .turning {
    position: absolute;
    right: 16px;
    bottom: 16px;
    z-index: 2;
    display: grid;
    justify-items: center;
    gap: 10px;
    width: 176px;
    padding: 12px;
    border-radius: 16px;
    background: rgb(0 0 0 / 55%);
    color: #fff;
    backdrop-filter: blur(12px);
  }
  .pad {
    display: grid;
    grid-template: repeat(3, 44px) / repeat(3, 44px);
  }
  .zoom {
    display: flex;
    gap: 12px;
  }
  .pad button,
  .zoom button {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border: 0;
    border-radius: 50%;
    background: rgb(255 255 255 / 14%);
    color: inherit;
    cursor: pointer;
    touch-action: none;
    user-select: none;
    -webkit-touch-callout: none;
  }
  .pad button:hover,
  .zoom button:hover {
    background: rgb(255 255 255 / 24%);
  }
  .pad .held,
  .zoom .held {
    background: #fff !important;
    color: #18181a;
  }
  select,
  form,
  input {
    width: 100%;
  }
  form {
    display: grid;
    gap: 6px;
  }
  p {
    margin: 0;
    text-align: center;
  }
  /* The picture of a phone is small: the buttons go to its sides. */
  @media (max-width: 760px) {
    .turning {
      right: 8px;
      bottom: 8px;
      left: 8px;
      grid-template: 1fr auto auto / auto minmax(0, 150px);
      justify-content: space-between;
      align-items: end;
      width: auto;
      padding: 0;
      background: none;
      backdrop-filter: none;
      pointer-events: none;
    }
    .turning > * {
      pointer-events: auto;
    }
    .pad {
      grid-row: 1 / 4;
    }
    .zoom {
      grid-row: 2;
      justify-self: end;
    }
    .turning > :is(select, form) {
      grid-row: 3;
    }
    .pad button,
    .zoom button {
      background: rgb(0 0 0 / 50%);
    }
    p {
      position: absolute;
      inset: auto 0 100%;
    }
  }
</style>
