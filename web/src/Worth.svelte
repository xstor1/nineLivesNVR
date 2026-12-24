<script lang="ts">
  /** What the language model has chosen, a line for each. */
  import type { Camera, Highlight } from "./api.ts";
  import { type Choice, eventLink, hasRecording } from "./events.ts";
  import { time } from "./now.svelte.ts";
  import { moment } from "./time.ts";

  interface Props {
    summary: Highlight[];
    cameras: ReadonlyMap<string, Camera>;
    choice?: Choice;
  }
  let { summary, cameras, choice }: Props = $props();
</script>

<ul aria-label="Worth knowing, chosen by the language model">
  {#each summary as { text, event } (event.id)}
    {const recorded = $derived(hasRecording(event, cameras.get(event.camera)?.oldest_ms))}
    <li>
      <svelte:element this={recorded ? "a" : "span"} class="line" href={recorded ? eventLink(event, choice) : undefined}>
        <span class="mute digits">{moment(event.start_ms, time.now)}</span>
        <b>{cameras.get(event.camera)?.title ?? event.camera}</b>
        <span>{text}</span>
      </svelte:element>
    </li>
  {/each}
</ul>

<style>
  ul {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    gap: 0 10px;
    padding: 6px 0;
  }
  a.line:hover span:last-child {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .digits {
    min-width: 8em;
  }
  b {
    font-weight: 500;
  }
  @media (max-width: 700px) {
    .digits {
      min-width: 0;
    }
  }
</style>
