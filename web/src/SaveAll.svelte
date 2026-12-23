<script lang="ts">
  /** Saves the same part of several cameras. */
  import { type Camera, clipUrl, createExport } from "./api.ts";
  import Icon from "./Icon.svelte";
  import { fileName, lasts, refused } from "./save.ts";
  import { clock, type Range } from "./time.ts";

  interface Props {
    /** Those that recorded something in this part. */
    cameras: Camera[];
    chosen: Range;
    /** Exports are possible on this server. */
    keeps: boolean;
    onclose: () => void;
  }
  let { cameras, chosen, keeps, onclose }: Props = $props();

  const cannot = $derived(refused(chosen[1] - chosen[0], cameras.length > 0, keeps));
  let busy = $state(false);
  let note = $state("");
  let kept = $state(false);
  $effect(() => {
    void [chosen, cameras.length];
    [kept, note] = [false, ""];
  });
  async function keep() {
    busy = true;
    note = "";
    const results = await Promise.allSettled(cameras.map((c) => createExport(c.name, ...chosen)));
    const failed = cameras.filter((_, i) => results[i]?.status === "rejected").map((c) => c.title);
    kept = failed.length < cameras.length;
    if (failed.length) note = `Not kept: ${failed.join(", ")}. Try again.`;
    busy = false;
  }
</script>

<div class="save">
  <p>
    <b>{lasts(chosen[1] - chosen[0])} of {cameras.length} {cameras.length === 1 ? "camera" : "cameras"}</b>
    <span class="small mute digits">{clock(chosen[0])} to {clock(chosen[1])}. Drag the ends on the time bar.</span>
  </p>
  {#if keeps}
    {#if kept}<a class="button" href="#exports">Show exports</a>
    {:else}<button class="button main" type="button" disabled={busy || Boolean(cannot.keep)} onclick={keep}>{busy ? "Keeping…" : "Keep all on the server"}</button>{/if}
  {/if}
  <button class="button icon" type="button" aria-label="Do not save" title="Do not save" onclick={onclose}><Icon name="close" size={18} /></button>
  <div class="files">
    {#if cannot.download}<span class="small mute">{cannot.download}</span>
    {:else}
      <span class="small mute">Download</span>
      {#each cameras as c (c.name)}
        <a class="link small" href={clipUrl(c.name, ...chosen)} download={fileName(c.title, chosen[0], "mp4")}>{c.title}</a>
      {/each}
    {/if}
  </div>
  {#if note}<p class="small red" role="alert">{note}</p>{/if}
</div>

<style>
  .save {
    display: grid;
    grid-template-columns: 1fr auto auto;
    align-items: center;
    gap: 8px;
  }
  p {
    display: grid;
    margin: 0;
  }
  b {
    font-weight: 500;
  }
  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
  }
  .files,
  p.red {
    grid-column: 1 / -1;
  }
  @media (max-width: 760px) {
    p {
      grid-column: 1 / -1;
    }
  }
</style>
