<script lang="ts" module>
  const LINES = {
    back: "M15 5l-7 7 7 7",
    next: "M9 5l7 7-7 7",
    calendar: "M7 5h10a3 3 0 0 1 3 3v9a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3V8a3 3 0 0 1 3-3zM4 10h16M8 3v4M16 3v4",
    full: "M4 9V6a2 2 0 0 1 2-2h3M15 4h3a2 2 0 0 1 2 2v3M20 15v3a2 2 0 0 1-2 2h-3M9 20H6a2 2 0 0 1-2-2v-3",
    leave: "M9 4v3a2 2 0 0 1-2 2H4M20 9h-3a2 2 0 0 1-2-2V4M15 20v-3a2 2 0 0 1 2-2h3M4 15h3a2 2 0 0 1 2 2v3",
    search: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM16 16l4.5 4.5",
    close: "M6 6l12 12M18 6L6 18",
    save: "M12 4v11M7 11l5 5 5-5M5 20h14",
    more: "M5 12h.01M12 12h.01M19 12h.01",
  };
  const SHAPES = {
    play: "M8 5.5v13a1 1 0 0 0 1.5.9l10.6-6.5a1 1 0 0 0 0-1.8L9.5 4.6A1 1 0 0 0 8 5.5z",
    pause:
      "M7.5 5h1.5a1.5 1.5 0 0 1 1.5 1.5v11a1.5 1.5 0 0 1-1.5 1.5h-1.5a1.5 1.5 0 0 1-1.5-1.5v-11a1.5 1.5 0 0 1 1.5-1.5zM15 5h1.5a1.5 1.5 0 0 1 1.5 1.5v11a1.5 1.5 0 0 1-1.5 1.5h-1.5a1.5 1.5 0 0 1-1.5-1.5v-11a1.5 1.5 0 0 1 1.5-1.5z",
  };
  export type IconName = keyof typeof LINES | keyof typeof SHAPES;
</script>

<script lang="ts">
  let { name, size = 22 }: { name: IconName; size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
  {#if name in SHAPES}
    <path fill="currentColor" d={SHAPES[name as keyof typeof SHAPES]} />
  {:else}
    <path
      fill="none"
      stroke="currentColor"
      stroke-width={name === "more" ? 4 : 2}
      stroke-linecap="round"
      stroke-linejoin="round"
      d={LINES[name as keyof typeof LINES]}
    />
  {/if}
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }
</style>
