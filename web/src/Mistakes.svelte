<script lang="ts">
  /** What the detection gets wrong again and again at one place, and a way to end it. */
  import { type Camera, getMistakes, type Mistake } from "./api.ts";
  import { isAside, never } from "./areas.ts";
  import { OBJECTS } from "./events.ts";
  import { ignoreThere } from "./ignore.ts";
  import { sentence } from "./setup.ts";

  let { cameras }: { cameras: ReadonlyMap<string, Camera> } = $props();

  const KEY = "mistakes-aside";
  /** Only this browser remembers it, so nothing is lost if it does not. */
  function read(): Record<string, number> {
    try {
      return JSON.parse(localStorage.getItem(KEY) ?? "{}") ?? {};
    } catch {
      return {};
    }
  }
  let aside = $state.raw(read());
  let found = $state.raw<Mistake[]>([]);
  let busy = $state(false);
  let refused = $state("");
  let saved = $state.raw<Mistake>();
  $effect(() => {
    let active = true;
    // It is only an offer. Without an answer there is none.
    getMistakes().then((list) => active && (found = list), () => {});
    return () => (active = false);
  });
  /** One at a time, because nobody asked for them. */
  const mistake = $derived(found.find((m) => cameras.has(m.camera) && !isAside(m, aside)));
  const title = (m: Mistake) => cameras.get(m.camera)?.title ?? m.camera;

  function put(m: Mistake) {
    aside = { ...aside, [`${m.camera}/${m.object}`]: m.last_ms };
    try {
      localStorage.setItem(KEY, JSON.stringify(aside));
    } catch {
      // Then it is asked again the next time.
    }
  }
  async function ignore(m: Mistake) {
    if (busy) return;
    [busy, refused] = [true, ""];
    try {
      await ignoreThere(m.camera, m);
      found = found.filter((other) => other !== m);
      saved = m;
    } catch (e) {
      refused = sentence(e);
    }
    busy = false;
  }
</script>

{#if saved}
  <p class="card done" role="status">
    <span
      >Saved. {title(saved)} stops looking for it there in a few seconds, and still looks for everything else.
      <a class="link" href="#zones/{saved.camera}">Show the place</a></span
    >
  </p>
{/if}
{#if mistake}
  <section class="card" aria-label="A mistake that comes back">
    <img src="/api/events/{mistake.event}/thumbnail.jpg" alt="" onerror={(i) => ((i.currentTarget as HTMLElement).style.visibility = "hidden")} />
    <div>
      <p>
        <b>Something in {title(mistake)} is taken for a {OBJECTS[mistake.object][0].toLowerCase()} again and again.</b>
      </p>
      <p class="small mute">
        {mistake.count} times at the same place in two weeks, and the language model doubted it each time.
      </p>
      {#if refused}<p class="small red" role="alert">{refused}</p>{/if}
    </div>
    <div class="row">
      <button class="button" type="button" disabled={busy} onclick={() => put(mistake)}>Not now</button>
      <button class="button main" type="button" disabled={busy} onclick={() => ignore(mistake)}
        >{busy ? "Saving…" : never(mistake.object)}</button
      >
    </div>
  </section>
{/if}

<style>
  section {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr) auto;
    align-items: center;
    gap: 16px;
    margin-bottom: 16px;
    padding: 12px 16px 12px 12px;
  }
  img {
    display: block;
    width: 96px;
    aspect-ratio: 4 / 3;
    border-radius: 10px;
    background: var(--fill);
    object-fit: cover;
  }
  p {
    margin: 0;
  }
  b {
    font-weight: 500;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
  .done {
    margin-bottom: 16px;
    padding: 12px 16px;
  }
  @media (max-width: 860px) {
    section {
      grid-template-columns: 96px minmax(0, 1fr);
      padding: 12px;
    }
    .row {
      grid-column: 1 / -1;
    }
  }
</style>
