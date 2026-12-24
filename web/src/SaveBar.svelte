<script lang="ts">
  /** Choosing a part of the recording by moving through it, and keeping it as a file. */
  import { clipUrl, createExport, setExportPicture } from "./api.ts";
  import { copyText } from "./copy.ts";
  import Icon from "./Icon.svelte";
  import { damagedFor, fileName, lasts, moveEnd, moveStart, refused, SPEEDS } from "./save.ts";
  import { clock, dayName, parseClock, type Range, startOfDay, withClock } from "./time.ts";

  interface Props {
    camera: string;
    title: string;
    /** The moment on the screen. */
    at: number;
    now: number;
    chosen: Range;
    /** Something was recorded in it, as far as it is known. */
    recorded: boolean;
    /** Where packets were lost. */
    damaged: Range[];
    /** The picture on the screen, if there is one. */
    picture: () => Promise<Blob | undefined>;
    /** Exports are possible on this server. */
    keeps: boolean;
    /** It is being played again and again. */
    repeat: boolean;
    onrepeat: () => void;
    /** All of what was seen at this moment, if it is not chosen yet. */
    whole?: Range;
    onwhole: (part: Range) => void;
    onclose: () => void;
  }
  let { camera, title, at, now, chosen = $bindable(), recorded, damaged, picture, keeps, repeat, onrepeat, whole, onwhole, onclose }: Props = $props();

  let note = $state("");
  /** The export that was made last. */
  let kept = $state<string>();
  let busy = $state(false);
  /** So many times faster, 1 for the recording as it is. */
  let speed = $state(1);
  const length = $derived(chosen[1] - chosen[0]);
  const days = $derived(startOfDay(chosen[0]) !== startOfDay(now) || startOfDay(chosen[1]) !== startOfDay(now));
  const harm = $derived(damagedFor(damaged, chosen));
  const cannot = $derived(refused(length, recorded, keeps));
  const speeds = $derived(SPEEDS.filter((s) => length / s >= 2000));
  const problem = $derived((keeps && cannot.keep) || (speed === 1 && cannot.download));
  $effect(() => {
    if (speed > 1 && !speeds.includes(speed)) speed = 1;
  });
  $effect(() => {
    void [chosen, speed];
    kept = undefined;
    note = "";
  });
  /** A time that was typed. What cannot be one becomes again what was there. */
  function typed(event: Event & { currentTarget: HTMLInputElement }, end: 0 | 1) {
    const time = parseClock(event.currentTarget.value);
    if (time) {
      const ms = Math.min(withClock(startOfDay(chosen[end]), time), now);
      chosen = end ? moveEnd(chosen, ms) : moveStart(chosen, ms, now);
    }
    event.currentTarget.value = clock(chosen[end]);
  }

  /** A small one for the list of exports. */
  async function small(blob: Blob): Promise<Blob | null> {
    const image = await createImageBitmap(blob);
    const canvas = document.createElement("canvas");
    canvas.width = 640;
    canvas.height = Math.round((640 * image.height) / image.width);
    canvas.getContext("2d")?.drawImage(image, 0, 0, canvas.width, canvas.height);
    image.close();
    return new Promise((done) => canvas.toBlob(done, "image/jpeg", 0.8));
  }
  async function keep() {
    if (busy) return;
    busy = true;
    note = "";
    try {
      const shown = await picture().catch(() => undefined);
      const id = await createExport(camera, ...chosen, speed);
      kept = id;
      const one = shown && (await small(shown));
      // It is only for looks, the video is safe without it.
      if (one) await setExportPicture(id, one).catch(() => {});
    } catch {
      if (!kept) note = "It could not be kept. Try again.";
    }
    busy = false;
  }
  let copied = $state(false);
  /** Leads to the moment on the screen. */
  async function copyLink() {
    copied = await copyText(`${location.origin}${location.pathname}#camera/${camera}/${Math.floor(at)}`);
    if (!copied) note = "The browser does not allow copying. The address of this page leads here, too.";
    setTimeout(() => (copied = false), 2500);
  }
  async function savePicture() {
    const [ms, blob] = [at, await picture()];
    if (!blob) return void (note = "There is no picture to save right now.");
    note = "";
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = fileName(title, ms, "jpg");
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
  }
</script>

<div class="save" role="group" aria-label="Save a part of the recording">
  <div class="ends">
    {#each [["Start here", "Start", "I"], ["End here", "End", "O"]] as const as [name, end, letter], i (name)}
      <div class="one">
        <button
          class="button"
          type="button"
          title="{name} ({letter})"
          onclick={() => (chosen = i ? moveEnd(chosen, at) : moveStart(chosen, at, now))}>{name}</button
        >
        <label>
          <span class={days ? "small mute" : "hidden"}>{days ? dayName(chosen[i ? 1 : 0], now) : end}</span>
          <input
            class="input digits"
            inputmode="numeric"
            autocomplete="off"
            aria-label="{end} of the part"
            value={clock(chosen[i ? 1 : 0])}
            onfocus={(e) => e.currentTarget.select()}
            onkeydown={(e) => e.key === "Enter" && e.currentTarget.blur()}
            onchange={(e) => typed(e, i ? 1 : 0)}
          />
        </label>
      </div>
    {/each}
    {#if whole}
      <button class="button" type="button" onclick={() => whole && onwhole(whole)}>Whole event</button>
    {/if}
    <button class="button" type="button" aria-pressed={repeat} onclick={onrepeat}>
      {repeat ? "Stop repeating" : "Play this part"}
    </button>
  </div>
  <div class="ends">
    <span class={["small", !kept && (note || problem) ? "red" : "mute"]} role="status">
      {#if kept}Being kept. <a href="#exports">Show exports</a>{:else}{note || problem || (speed > 1 ? `${lasts(length)} in ${lasts(length / speed)}` : lasts(length)) + (harm ? `, picture damaged for ${lasts(harm)}` : "")}{/if}
    </span>
    <button class="button" type="button" title="For somebody who can open this page, too" onclick={copyLink}>{copied ? "Link copied" : "Copy link"}</button>
    <button class="button" type="button" onclick={savePicture}>Save picture</button>
    {#if keeps && speeds.length}
      <select class="button" aria-label="Speed of the video" bind:value={speed}>
        <option value={1}>Normal speed</option>
        {#each speeds as s (s)}<option value={s}>Time-lapse {s}×</option>{/each}
      </select>
    {/if}
    {#if keeps}
      <button class={["button", speed > 1 && "main"]} type="button" disabled={busy || !!kept || !!cannot.keep} onclick={keep}>Keep on server</button>
    {/if}
    {#if speed > 1}
      <!-- Fast motion is made on the server. -->
    {:else if cannot.download}
      <button class="button main" type="button" disabled>Download video</button>
    {:else}
      <a class="button main" href={clipUrl(camera, ...chosen)} download={fileName(title, chosen[0], "mp4")}>Download video</a>
    {/if}
    <button class="button icon" type="button" aria-label="Close" title="Close" onclick={onclose}>
      <Icon name="close" />
    </button>
  </div>
</div>

<style>
  .save,
  .ends {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }
  .save {
    position: relative;
    justify-content: space-between;
    padding: 10px;
    border-radius: 12px;
    background: var(--fill);
  }
  .small a {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .one,
  label {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .input {
    width: 92px;
    height: 44px;
    padding: 0 10px;
    font-weight: 500;
    text-align: center;
  }
  label {
    margin-right: 8px;
  }
  /* Otherwise it would get a line of its own. */
  .icon {
    position: absolute;
    top: 10px;
    right: 10px;
  }
  .ends:first-child {
    padding-right: 56px;
  }
  @media (max-width: 760px) {
    .ends {
      width: 100%;
    }
    .ends:first-child {
      padding-right: 0;
    }
    .one {
      width: 100%;
    }
    .one .button {
      width: 110px;
    }
    .ends .small {
      width: 100%;
    }
    .ends > .button:not(.icon) {
      flex: 1 0 auto;
    }
  }
</style>
