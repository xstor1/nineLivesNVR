<script lang="ts">
  /** Lets somebody look closer at the pictures in it: with a wheel, two fingers or by pressing twice. */
  import type { Snippet } from "svelte";
  import { isWhole, moveBy, toggleAt, Wheel, WHOLE, wheelFactor, type Zoom, zoomAt, zoomText } from "./zoom.ts";

  interface Props {
    zoom?: Zoom;
    /** One of several pictures, each of which leads to its camera. */
    tile?: boolean;
    children: Snippet;
  }
  let { zoom = $bindable(WHOLE), tile = false, children }: Props = $props();

  let box = $state<HTMLElement>();
  let moving = $state(false);
  const fingers = new Map<number, [x: number, y: number]>();
  let tap: { ms: number; x: number; y: number } | undefined;
  let moved = false;

  function place(x: number, y: number): [number, number] {
    const at = box?.getBoundingClientRect();
    return at ? [(x - at.left) / at.width, (y - at.top) / at.height] : [0.5, 0.5];
  }
  /** The middle of the fingers and how far they are apart. */
  function hand() {
    const all = [...fingers.values()];
    const mean = (i: 0 | 1) => all.reduce((sum, f) => sum + f[i], 0) / all.length;
    const [a, b] = all;
    return { x: mean(0), y: mean(1), apart: a && b ? Math.hypot(a[0] - b[0], a[1] - b[1]) : 0 };
  }

  function down(event: PointerEvent) {
    if (event.button !== 0) return;
    if (!fingers.size) moved = false;
    fingers.set(event.pointerId, [event.clientX, event.clientY]);
    // While the whole picture is seen, one finger moves the page.
    if (fingers.size > 1 || !isWhole(zoom)) box?.setPointerCapture(event.pointerId);
  }
  function move(event: PointerEvent) {
    if (!fingers.has(event.pointerId) || !box) return;
    const before = hand();
    fingers.set(event.pointerId, [event.clientX, event.clientY]);
    const now = hand();
    const { width, height } = box.getBoundingClientRect();
    if (Math.hypot(now.x - before.x, now.y - before.y) > 2 || fingers.size > 1) moved = true;
    if (fingers.size > 1 && before.apart > 10) zoom = zoomAt(zoom, now.apart / before.apart, place(now.x, now.y));
    if (!isWhole(zoom)) {
      moving = true;
      zoom = moveBy(zoom, (now.x - before.x) / width, (now.y - before.y) / height);
    }
  }
  function up(event: PointerEvent) {
    if (!fingers.delete(event.pointerId)) return;
    if (!fingers.size) moving = false;
    // Phones do not report two quick taps as such everywhere.
    if (event.type !== "pointerup" || event.pointerType !== "touch" || moved) return;
    const last = tap;
    tap = { ms: event.timeStamp, x: event.clientX, y: event.clientY };
    if (!tile && last && tap.ms - last.ms < 320 && Math.hypot(tap.x - last.x, tap.y - last.y) < 40) {
      zoom = toggleAt(zoom, place(tap.x, tap.y));
      tap = undefined;
    }
  }
  let mouse = false;

  /** Not in the template, because the page must not move at the same time. */
  const wheel = (node: HTMLElement) => {
    const turns = new Wheel();
    const elsewhere = (event: WheelEvent) => {
      if (!(event.target instanceof Node && node.contains(event.target))) turns.elsewhere(event.timeStamp);
    };
    const turn = (event: WheelEvent) => {
      if (!event.deltaY) return;
      // Two fingers on a touchpad always mean the picture.
      if (!turns.enlarges(event.timeStamp, event.deltaY, isWhole(zoom)) && !event.ctrlKey) return;
      event.preventDefault();
      const factor = wheelFactor(event.ctrlKey ? event.deltaY * 4 : event.deltaY, event.deltaMode === 1);
      zoom = zoomAt(zoom, factor, place(event.clientX, event.clientY));
    };
    node.addEventListener("wheel", turn, { passive: false });
    window.addEventListener("wheel", elsewhere, { passive: true, capture: true });
    return () => {
      node.removeEventListener("wheel", turn);
      window.removeEventListener("wheel", elsewhere, { capture: true });
    };
  };
</script>

<!-- The keys + and - do the same. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class={["box", { close: !isWhole(zoom), moving }]}
  bind:this={box}
  {@attach wheel}
  onpointerdown={(e) => {
    mouse = e.pointerType !== "touch";
    down(e);
  }}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  ondragstart={(e) => e.preventDefault()}
  onclickcapture={(e) => {
    // Moving the picture is not pressing it.
    if (tile && moved) e.preventDefault();
  }}
  ondblclick={(e) => {
    if (mouse && !tile) zoom = toggleAt(zoom, place(e.clientX, e.clientY));
  }}
>
  <div
    class="picture"
    style:transform={isWhole(zoom) ? undefined : `translate(${zoom.x * 100}%, ${zoom.y * 100}%) scale(${zoom.scale})`}
  >
    {@render children()}
  </div>
  {#if tile && !isWhole(zoom)}<span class="much digits">{zoomText(zoom)}</span>{/if}
</div>

<style>
  .box {
    position: absolute;
    inset: 0;
    overflow: hidden;
    touch-action: pan-y;
    user-select: none;
    -webkit-user-select: none;
  }
  .close {
    touch-action: none;
    cursor: grab;
  }
  .moving {
    cursor: grabbing;
  }
  .much {
    position: absolute;
    top: 8px;
    right: 8px;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgb(17 17 19 / 0.78);
    color: #f2f2f3;
    font-size: 13px;
    line-height: 18px;
  }
  .picture {
    position: absolute;
    inset: 0;
    transform-origin: 0 0;
  }
</style>
