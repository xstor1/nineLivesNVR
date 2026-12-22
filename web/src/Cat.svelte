<script lang="ts">
  /** The eyes are closed whenever there is nothing to see. */
  let { size = 40, asleep = false }: { size?: number; asleep?: boolean } = $props();
</script>

<svg width={size} height={size} viewBox="40 16 224 224" fill="none" aria-hidden="true">
  <path
    class="fur"
    d="M58 152 L50 44 C49 28 62 24 74 33 L116 65 C138 59 166 59 188 65 L230 33 C242 24 255 28 254 44 L246 152 C246 200 206 224 152 224 C98 224 58 200 58 152 Z"
  />
  {#if asleep}
    <path class="lid" d="M78 140 Q107 166 136 140 M168 140 Q197 166 226 140" />
  {:else}
    {#each [107, 197] as x (x)}
      <circle class="eye" cx={x} cy="138" r="33" />
      <ellipse class="fur" cx={x} cy="138" rx="11" ry="23" />
    {/each}
  {/if}
  <path class="eye" d="M142 176 h20 l-10 11 z" />
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }
  .fur {
    fill: currentColor;
  }
  .eye {
    fill: var(--behind, var(--bg));
  }
  .lid {
    stroke: var(--behind, var(--bg));
    stroke-width: 9;
    stroke-linecap: round;
  }
</style>
