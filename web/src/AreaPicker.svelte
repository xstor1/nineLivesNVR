<script lang="ts">
  /** A part of the picture: drawn with a finger or mouse, then shown. */
  import { type Part, partBetween, type Place } from "./motion.ts";

  interface Props {
    /** Width of the picture for its height. */
    ratio?: number;
    part?: Part;
    /** Missing if it is only shown. */
    onpick?: (part: Part) => void;
  }
  let { ratio = 16 / 9, part, onpick }: Props = $props();

  let frame = $state<HTMLElement>();
  let corner = $state.raw<Place>();
  let other = $state.raw<Place>();
  const shown = $derived(corner && other ? partBetween(corner, other) : part);

  function place(event: PointerEvent): Place {
    const box = frame?.getBoundingClientRect();
    return box ? [(event.clientX - box.left) / box.width, (event.clientY - box.top) / box.height] : [0, 0];
  }
  function down(event: PointerEvent & { currentTarget: HTMLElement }) {
    if (event.button !== 0 || corner) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    corner = other = place(event);
  }
  function up(event: PointerEvent) {
    if (!corner) return;
    const drawn = partBetween(corner, place(event));
    corner = other = undefined;
    // Beside the picture there is nothing.
    if (event.type === "pointerup" && drawn.w > 0 && drawn.h > 0) onpick?.(drawn);
  }
</script>

<!-- The keys P and N lead through the results; a place in a picture cannot be chosen without pointing. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class={["area", onpick && "draws"]}
  style:--ratio={ratio}
  onpointerdown={onpick && down}
  onpointermove={(e) => corner && (other = place(e))}
  onpointerup={up}
  onpointercancel={up}
>
  <div class="frame" bind:this={frame}>
    {#if shown}
      <span
        class="part"
        style:left="{shown.x * 100}%"
        style:top="{shown.y * 100}%"
        style:width="{shown.w * 100}%"
        style:height="{shown.h * 100}%"
      ></span>
    {/if}
  </div>
</div>

<style>
  .area {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    overflow: hidden;
    container-type: size;
    pointer-events: none;
  }
  .draws {
    background: rgb(17 17 19 / 0.25);
    cursor: crosshair;
    pointer-events: auto;
    touch-action: none;
    user-select: none;
    -webkit-user-select: none;
  }
  /* The same as the picture below it. */
  .frame {
    position: relative;
    width: min(100cqw, 100cqh * var(--ratio));
    height: min(100cqh, 100cqw / var(--ratio));
  }
  .part {
    position: absolute;
    border: 2px solid #f2f2f3;
    border-radius: 4px;
    /* Visible on light pictures, too. */
    box-shadow:
      0 0 0 1px rgb(17 17 19 / 0.6),
      inset 0 0 0 1px rgb(17 17 19 / 0.6);
  }
</style>
