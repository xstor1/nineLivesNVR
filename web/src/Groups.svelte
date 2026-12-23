<script lang="ts">
  /** Shows only the cameras of some groups. */
  import type { Camera } from "./api.ts";
  import { chosenText, groupLink, MOST_BUTTONS, toggled } from "./groups.ts";

  let { cameras, page, groups: wanted }: { cameras: Camera[]; page: "home" | "wall"; groups: string[] } = $props();
  const all = $derived([...new Set(cameras.flatMap((c) => c.groups))]);
  const chosen = $derived(wanted.filter((g) => all.includes(g)));
  const count = (group: string) => cameras.filter((c) => c.groups.includes(group)).length;
  let open = $state(false);
  let box = $state<HTMLElement>();
</script>

<svelte:window
  onkeydowncapture={(e) => {
    if (e.key !== "Escape" || !open) return;
    e.preventDefault();
    e.stopPropagation();
    open = false;
  }}
  onpointerdown={(e) => {
    if (open && !box?.contains(e.target as Node)) open = false;
  }}
/>

{#if all.length > MOST_BUTTONS}
  <div class="drop" bind:this={box}>
    <button class={["button", chosen.length && "main"]} type="button" aria-expanded={open} onclick={() => (open = !open)}>
      <span>{chosenText(chosen)}</span>
    </button>
    {#if open}
      <div class="card pop" role="group" aria-label="Groups of cameras">
        <label>
          <input type="checkbox" checked={!chosen.length} onchange={() => location.replace(groupLink(page, []))} />All
          <span class="mute small digits">{cameras.length}</span>
        </label>
        <hr />
        {#each all as g (g)}
          <label>
            <input
              type="checkbox"
              checked={chosen.includes(g)}
              onchange={() => location.replace(groupLink(page, toggled(chosen, g)))}
            /><span class="name">{g}</span><span class="mute small digits">{count(g)}</span>
          </label>
        {/each}
      </div>
    {/if}
  </div>
{:else if all.length}
  <nav aria-label="Groups of cameras">
    <a class={["button", !chosen.length && "main"]} href={groupLink(page, [])} aria-current={!chosen.length}>All</a>
    {#each all as g (g)}
      <a class={["button", chosen.includes(g) && "main"]} href={groupLink(page, toggled(chosen, g))} aria-current={chosen.includes(g)}
        >{g}</a
      >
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
  .drop {
    position: relative;
    justify-self: start;
  }
  .drop > .button {
    max-width: 320px;
  }
  .button span {
    max-width: 100%;
    overflow: hidden;
    line-height: 20px;
    text-overflow: ellipsis;
  }
  .pop {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 5;
    width: 268px;
    max-height: min(480px, 70dvh);
    padding: 8px;
    overflow-y: auto;
    box-shadow: var(--shadow);
  }
  label {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 4px 10px;
    border-radius: 8px;
    cursor: pointer;
  }
  label:hover {
    background: var(--fill);
  }
  label .small {
    margin-left: auto;
  }
  .name {
    overflow-wrap: anywhere;
  }
  input {
    flex: none;
    width: 18px;
    height: 18px;
    margin: 0;
    accent-color: var(--ink);
  }
  hr {
    margin: 6px 10px;
    border: 0;
    border-top: 1px solid var(--line);
  }
</style>
