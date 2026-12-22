<script lang="ts">
  /** Choosing a part of the recording by moving through it, and keeping it as a file. */
  import { clipUrl } from "./api.ts";
  import Icon from "./Icon.svelte";
  import { fileName, lasts, LONGEST, moveEnd, moveStart } from "./save.ts";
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
    onclose: () => void;
  }
  let { camera, title, at, now, chosen = $bindable(), recorded, picture, onclose }: Props = $props();

  let note = $state("");
  const length = $derived(chosen[1] - chosen[0]);
  const days = $derived(startOfDay(chosen[0]) !== startOfDay(now) || startOfDay(chosen[1]) !== startOfDay(now));
  const problem = $derived(
    length > LONGEST ? "At most one hour at once." : recorded ? "" : "Nothing was recorded in this part.",
  );
  const text = (ms: number) => (days ? `${dayName(ms, now)}, ${clock(ms)}` : clock(ms));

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
    <span class={["small", problem ? "red" : "mute"]} role="status">{note || problem || lasts(length)}</span>
    <button class="button" type="button" onclick={savePicture}>Save picture</button>
    {#if problem}
      <button class="button main" type="button" disabled>Save video</button>
    {:else}
      <a class="button main" href={clipUrl(camera, ...chosen)} download={fileName(title, chosen[0], "mp4")}>Save video</a>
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
