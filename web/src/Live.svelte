<script lang="ts">
  import type { Camera } from "./api.ts";
  import Tile from "./Tile.svelte";

  let { cameras }: { cameras: Camera[] } = $props();
</script>

<div class="grid">
  {#each cameras as camera (camera.name)}
    <Tile {camera} />
  {/each}
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(20rem, 100%), 1fr));
    gap: 0.75rem;
  }
</style>
