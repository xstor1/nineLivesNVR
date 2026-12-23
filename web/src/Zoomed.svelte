<script lang="ts">
  /** Lets somebody look closer at the pictures in it: with a wheel, two fingers or by pressing twice. */
  import type { Snippet } from "svelte";
  import { isWhole, moveBy, toggleAt, WHOLE, wheelFactor, type Zoom, zoomAt } from "./zoom.ts";

  interface Props {
    zoom: Zoom;
    children: Snippet;
  }
  let { zoom = $bindable(), children }: Props = $props();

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
    if (last && tap.ms - last.ms < 320 && Math.hypot(tap.x - last.x, tap.y - last.y) < 40) {
      zoom = toggleAt(zoom, place(tap.x, tap.y));
      tap = undefined;
    }
  }
  let mouse = false;

  /** Not in the template, because the page must not move at the same time. */
  const wheel = (node: HTMLElement) => {
    const turn = (event: WheelEvent) => {
      // Whoever scrolls through the page only passes the picture. Two fingers on a touchpad always mean it.
      const passes = isWhole(zoom) && !event.ctrlKey && (event.deltaY >= 0 || window.scrollY > 0);
      if (passes || !event.deltaY) return;
      event.preventDefault();
      const factor = wheelFactor(event.ctrlKey ? event.deltaY * 4 : event.deltaY, event.deltaMode === 1);
      zoom = zoomAt(zoom, factor, place(event.clientX, event.clientY));
    };
    node.addEventListener("wheel", turn, { passive: false });
    return () => node.removeEventListener("wheel", turn);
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
  ondblclick={(e) => {
    if (mouse) zoom = toggleAt(zoom, place(e.clientX, e.clientY));
  }}
>
  <div
    class="picture"
    style:transform={isWhole(zoom) ? undefined : `translate(${zoom.x * 100}%, ${zoom.y * 100}%) scale(${zoom.scale})`}
  >
    {@render children()}
  </div>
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
  .picture {
    position: absolute;
    inset: 0;
    transform-origin: 0 0;
  }
</style>
