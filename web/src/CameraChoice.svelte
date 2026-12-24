<script lang="ts">
  /** Which cameras somebody may see: all, also later ones, or only those that are chosen. */
  import type { Camera } from "./api.ts";
  import { toggled } from "./accounts.ts";

  let { cameras, seen = $bindable() }: { cameras: Camera[]; seen: string[] | null } = $props();
</script>

<div class="choice" role="group" aria-label="Which cameras this person may see">
  <button type="button" aria-pressed={seen === null} onclick={() => (seen = null)}>All cameras</button>
  <button type="button" aria-pressed={seen !== null} onclick={() => (seen ??= [])}>Only some</button>
</div>
{#if seen}
  <div class="cameras" role="group" aria-label="Cameras">
    {#each cameras as { name, title } (name)}
      <button type="button" class="button" aria-pressed={seen.includes(name)} onclick={() => (seen = toggled(seen ?? [], name))}>{title}</button>
    {/each}
  </div>
{/if}

<style>
  .cameras {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .cameras .button[aria-pressed="true"] {
    border-color: var(--ink);
    background: var(--ink);
    color: var(--on);
  }
</style>
