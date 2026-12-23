<script lang="ts">
  /** What is being looked for, as far as it is known: the examples in the order of time, from camera to camera. */
  import { type Camera, type Found, thumbnailUrl } from "./api.ts";
  import { LEAD, nameOf } from "./events.ts";
  import Icon from "./Icon.svelte";
  import { clock, moment } from "./time.ts";
  import { togetherLink } from "./together.ts";

  interface Props {
    /** In the order of time. */
    events: Found[];
    /** Something drawn around in a picture. */
    spot?: { url?: string; camera: string; ms: number };
    /** So many events are something else. */
    others: number;
    cameras: Map<string, Camera>;
    now: number;
    link: (e: Found) => string;
    onremove: (id: number) => void;
    onforget: () => void;
    onclose: () => void;
  }
  let { events, spot, others, cameras, now, link, onremove, onforget, onclose }: Props = $props();

  const title = (camera: string) => cameras.get(camera)?.title ?? camera;
  const places = $derived([...new Set(events.map((e) => e.camera))].filter((c) => cameras.has(c)));
  const [first] = $derived(events);
  const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
</script>

<section class="card" aria-label="What is looked for">
  <header>
    <p>
      <b>{events.length > 1 ? `Seen ${events.length} times on ${count(places.length, "camera")}` : "Looks like this"}</b>
      <span class="small mute">
        {events.length + others < 2 ? "Say below what is the same and what is not, and the search becomes better." : "Every answer makes the search better."}
        {#if others}
          {count(others, "event")} left out. <button class="link" type="button" onclick={onforget}>Take back</button>
        {/if}
      </span>
    </p>
    {#if places.length > 1 && first}
      <a class="button" href={togetherLink(places, first.start_ms - LEAD)}><Icon name="together" size={18} /><span class="desk">Side by side</span></a>
    {/if}
    <button class="button icon" type="button" aria-label="End the comparison" title="End the comparison" onclick={onclose}><Icon name="close" size={18} /></button>
  </header>
  <ol>
    {#if spot}
      <li>
        <a href="#camera/{spot.camera}/{spot.ms}" title="Go there">
          {#if spot.url}<img class="whole" src={spot.url} alt="What was drawn around" />{/if}
          <span>{title(spot.camera)}</span>
          <span class="small mute digits">{moment(spot.ms, now)}</span>
        </a>
      </li>
    {/if}
    {#each events as e, i (e.id)}
      {const before = $derived(events[i - 1])}
      <li>
        <a href={link(e)} title="Play the recording">
          <img src={thumbnailUrl(e)} alt={nameOf(e)} />
          <span>{title(e.camera)}</span>
          <span class="small mute digits">{before && e.start_ms - before.start_ms < 6 * 3_600_000 ? clock(e.start_ms) : moment(e.start_ms, now)}</span>
        </a>
        {#if events.length > 1 || spot}
          <button type="button" aria-label="Not this one" title="Not this one" onclick={() => onremove(e.id)}><Icon name="close" size={14} /></button>
        {/if}
      </li>
    {/each}
  </ol>
</section>

<style>
  section {
    display: grid;
    gap: 12px;
    min-width: 0;
    padding: 14px 16px 16px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  p {
    display: grid;
    flex: 1;
    min-width: 0;
    margin: 0;
  }
  b {
    font-weight: 500;
  }
  ol {
    display: flex;
    gap: 10px;
    margin: 0;
    padding: 0;
    overflow-x: auto;
    list-style: none;
  }
  .button:not(.icon) {
    grid-auto-flow: column;
    gap: 8px;
  }
  li {
    position: relative;
    flex: none;
    width: 128px;
  }
  a:not(.button) {
    display: grid;
  }
  li span {
    overflow: hidden;
    line-height: 20px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  img {
    width: 100%;
    aspect-ratio: 4 / 3;
    margin-bottom: 6px;
    border-radius: 10px;
    background: var(--fill);
    object-fit: cover;
  }
  .whole {
    object-fit: contain;
  }
  li button {
    position: absolute;
    top: 6px;
    right: 6px;
    display: grid;
    place-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 8px;
    background: rgb(17 17 19 / 0.78);
    color: #f2f2f3;
    cursor: pointer;
  }
</style>
