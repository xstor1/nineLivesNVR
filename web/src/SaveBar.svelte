<script lang="ts">
  /** Choosing a part of the recording by moving through it, and keeping it as a file. */
  import { clipUrl, createExport, setExportPicture } from "./api.ts";
  import Icon from "./Icon.svelte";
  import { fileName, lasts, moveEnd, moveStart, refused } from "./save.ts";
  import { clock, dayName, type Range, startOfDay } from "./time.ts";

  interface Props {
    camera: string;
    title: string;
    /** The moment on the screen. */
    at: number;
    now: number;
    chosen: Range;
    /** Something was recorded in it, as far as it is known. */
    recorded: boolean;
    /** The picture on the screen, if there is one. */
    picture: () => Promise<Blob | undefined>;
    /** Exports are possible on this server. */
    keeps: boolean;
    onclose: () => void;
  }
  let { camera, title, at, now, chosen = $bindable(), recorded, picture, keeps, onclose }: Props = $props();

  let note = $state("");
  /** The export that was made last. */
  let kept = $state<string>();
  let busy = $state(false);
  const length = $derived(chosen[1] - chosen[0]);
  const days = $derived(startOfDay(chosen[0]) !== startOfDay(now) || startOfDay(chosen[1]) !== startOfDay(now));
  const cannot = $derived(refused(length, recorded, keeps));
  const problem = $derived((keeps && cannot.keep) || cannot.download);
  $effect(() => {
    void chosen;
    kept = undefined;
    note = "";
  });
  const text = (ms: number) => (days ? `${dayName(ms, now)}, ${clock(ms)}` : clock(ms));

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
      const id = await createExport(camera, ...chosen);
      kept = id;
      const one = shown && (await small(shown));
      // It is only for looks, the video is safe without it.
      if (one) await setExportPicture(id, one).catch(() => {});
    } catch {
      if (!kept) note = "It could not be kept. Try again.";
    }
    busy = false;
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
    <button class="button" type="button" onclick={() => (chosen = moveStart(chosen, at, now))}>Start here</button>
    <span class="digits">{text(chosen[0])}</span>
    <button class="button" type="button" onclick={() => (chosen = moveEnd(chosen, at))}>End here</button>
    <span class="digits">{text(chosen[1])}</span>
  </div>
  <div class="ends">
    <span class={["small", !kept && (note || problem) ? "red" : "mute"]} role="status">
      {#if kept}Being kept. <a href="#exports">Show exports</a>{:else}{note || problem || lasts(length)}{/if}
    </span>
    <button class="button" type="button" onclick={savePicture}>Save picture</button>
    {#if keeps}
      <button class="button" type="button" disabled={busy || !!kept || !!cannot.keep} onclick={keep}>Keep on server</button>
    {/if}
    {#if cannot.download}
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
  .ends .digits {
    margin-right: 8px;
    font-weight: 500;
  }
  @media (max-width: 760px) {
    .ends {
      width: 100%;
    }
    .ends:first-child {
      display: grid;
      grid-template-columns: auto 1fr;
    }
    .ends .small {
      width: 100%;
    }
    .ends:last-child .button:not(.icon) {
      flex: 1;
    }
  }
</style>
