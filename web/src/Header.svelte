<script lang="ts">
  import type { Snippet } from "svelte";
  import Menu from "./Menu.svelte";

  interface Props {
    title: string;
    /** Where the title leads, if it speaks about one camera. */
    href?: string;
    lead: Snippet;
    detail: Snippet;
    actions?: Snippet;
    onlogout?: () => void;
  }
  let { title, href, lead, detail, actions, onlogout }: Props = $props();
</script>

<header>
  {@render lead()}
  <div class="text">
    <h1>{#if href}<a {href}>{title}</a>{:else}{title}{/if}</h1>
    <p class="mute">{@render detail()}</p>
  </div>
  <div class="actions">
    {@render actions?.()}
    <Menu {onlogout} />
  </div>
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
  @media (max-width: 760px) {
    header {
      gap: 12px;
    }
    h1 {
      font-size: 20px;
    }
  }
</style>
