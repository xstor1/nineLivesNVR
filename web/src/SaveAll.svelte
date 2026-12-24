<script lang="ts">
  /** Saves the same part of several cameras. */
  import { type Camera, clipUrl, createExport } from "./api.ts";
  import Icon from "./Icon.svelte";
  import { damagedFor, fileName, lasts, refused } from "./save.ts";
  import { clock, type Range } from "./time.ts";

  interface Props {
    /** Those that recorded something in this part. */
    cameras: Camera[];
    chosen: Range;
    /** Where packets were lost, by camera. */
    damaged: Record<string, Range[]>;
    /** Exports are possible on this server. */
    keeps: boolean;
    onclose: () => void;
  }
  let { cameras, chosen, damaged, keeps, onclose }: Props = $props();

  const cannot = $derived(refused(chosen[1] - chosen[0], cameras.length > 0, keeps));
  const harmed = $derived(cameras.flatMap((c) => {
    const ms = damagedFor(damaged[c.name] ?? [], chosen);
    return ms ? `${c.title} for ${lasts(ms)}` : [];
  }));
  let busy = $state(false);
  let note = $state("");
  /** Names of the cameras that are kept already. */
  let done = $state.raw<string[]>([]);
  const kept = $derived(cameras.length > 0 && cameras.every((c) => done.includes(c.name)));
  const time = $derived(chosen.join());
  $effect(() => {
    void time;
    [done, note] = [[], ""];
  });
  async function keep() {
    busy = true;
    note = "";
    const [open, asked] = [cameras.filter((c) => !done.includes(c.name)), time];
    const results = await Promise.allSettled(open.map((c) => createExport(c.name, ...chosen)));
    busy = false;
    if (time !== asked) return;
    const failed = open.filter((_, i) => results[i]?.status === "rejected").map((c) => c.title);
    done = [...done, ...open.filter((c) => !failed.includes(c.title)).map((c) => c.name)];
    if (failed.length) note = `Not kept: ${failed.join(", ")}. Try again.`;
  }
</script>

<div class="save">
  <p>
    <b>{lasts(chosen[1] - chosen[0])} of {cameras.length} {cameras.length === 1 ? "camera" : "cameras"}</b>
    <span class="small mute digits">{clock(chosen[0])} to {clock(chosen[1])}. Drag the ends on the time bar.</span>
  </p>
  {#if keeps}
    {#if kept}<a class="button" href="#exports">Show exports</a>
    {:else}<button class="button main" type="button" disabled={busy || Boolean(cannot.keep)} onclick={keep}>{busy ? "Keeping…" : done.length ? "Keep the others" : "Keep all on the server"}</button>{/if}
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
  {#if harmed.length}<p class="small mute whole">Picture damaged: {harmed.join(", ")}</p>{/if}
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
  .whole {
    grid-column: 1 / -1;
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
