<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";
  import { menu } from "./menu.svelte.ts";

  interface Props {
    title: string;
    /** Where the title leads, if it speaks about one camera. */
    href?: string;
    /** One of the pages in the menu, so there is nothing to go back to. */
    top?: boolean;
    lead?: Snippet;
    detail: Snippet;
    actions?: Snippet;
  }
  let { title, href, top = true, lead, detail, actions }: Props = $props();
</script>

<header>
  {#if top}
    <button class="button icon phone" type="button" aria-label="Menu" title="Menu" onclick={() => (menu.open = true)}>
      <Icon name="menu" />
    </button>
  {:else}{@render lead?.()}{/if}
  <div class="text">
    <h1>{#if href}<a {href}>{title}</a>{:else}{title}{/if}</h1>
    <p class="mute">{@render detail()}</p>
  </div>
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
</header>

<style>
  header {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  .text {
    flex: 1;
    min-width: 0;
  }
  h1 {
    overflow-wrap: anywhere;
  }
  h1 a:hover {
    text-decoration: underline;
    text-decoration-thickness: 2px;
    text-underline-offset: 4px;
  }
  p {
    margin-top: 2px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  @media (min-width: 761px) {
    .phone {
      display: none;
    }
  }
  @media (max-width: 760px) {
    header {
      gap: 12px;
    }
    h1 {
      font-size: 20px;
    }
  }
</style>
