<script lang="ts">
  /** All keys, by where they work: the same one may do something else in another place. */
  import { KEYS } from "./keys.ts";
</script>

{#each KEYS as [title, keys] (title)}
  <section>
    <h3 class="small mute">{title}</h3>
    <dl>
      {#each keys as [key, what] (key)}
        <div><dt>{key}</dt><dd>{what}</dd></div>
      {/each}
    </dl>
  </section>
{/each}

<style>
  section {
    width: 100%;
  }
  section + section {
    margin-top: 18px;
  }
  h3 {
    margin: 0 0 6px;
    font-weight: 400;
  }
  dl {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(270px, 100%), 1fr));
    gap: 0 28px;
    margin: 0;
  }
  dl div {
    display: flex;
    gap: 14px;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
  }
  dt {
    flex: none;
    width: 84px;
    font-weight: 500;
  }
  dd {
    margin: 0;
    color: var(--mute);
  }
</style>
