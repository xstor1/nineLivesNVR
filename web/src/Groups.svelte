<script lang="ts">
  /** Shows only the cameras of one group. The choice is in the address, so every screen keeps its own. */
  import type { Camera } from "./api.ts";

  let { cameras, page, group }: { cameras: Camera[]; page: "home" | "wall"; group?: string } = $props();
  const groups = $derived([...new Set(cameras.map((c) => c.group).filter((g) => g !== null))]);
  const link = (group?: string) => `#${page}${group ? `?${new URLSearchParams({ group })}` : ""}`;
</script>

{#if groups.length}
  <nav aria-label="Groups of cameras">
    {#each [undefined, ...groups] as g (g)}
      <a class={["button", g === group && "main"]} href={link(g)} aria-current={g === group}>{g ?? "All"}</a>
    {/each}
  </nav>
{/if}

<style>
  nav {
    display: flex;
    gap: 8px;
    overflow-x: auto;
  }
  a {
    flex: none;
  }
</style>
