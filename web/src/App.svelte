<script lang="ts">
  import { getOverview, getSession, HttpError, logOut, type Overview, type Session } from "./api.ts";
  import CameraView from "./CameraView.svelte";
  import Cat from "./Cat.svelte";
  import EventList from "./EventList.svelte";
  import Home from "./Home.svelte";
  import { parseChoice } from "./events.ts";
  import Login from "./Login.svelte";
  import { runClock, setServerTime, time } from "./now.svelte.ts";
  import { summary } from "./status.ts";
  import { moment } from "./time.ts";
  import Wall from "./Wall.svelte";

  let session = $state<Session>();
  let overview = $state<Overview>();
  let failures = $state(0);
  let hash = $state(location.hash);

  // `#camera/NAME` is live, `#camera/NAME/TIME` a moment that can be bookmarked or sent,
  // `#events?object=dog` a list of events.
  const address = $derived(hash.slice(1).split("?"));
  const route = $derived((address[0] ?? "").split("/"));
  const camera = $derived(
    route[0] === "camera" ? overview?.cameras.find((c) => c.name === route[1]) : undefined,
  );
  const start = $derived(Number(route[2]) || undefined);
  const inside = $derived(session !== undefined && (!session.login_required || session.user !== null));
  const health = $derived(overview && summary(overview));
  const onlogout = $derived(session?.login_required ? leave : undefined);
  const stopped = $derived(overview && !overview.recorder.running ? overview.recorder : undefined);

  $effect(() => {
    if (!session) return;
    // Seen even when the page is one of many tabs.
    document.title = [health?.bad ? health.title : camera?.title, session.app].filter(Boolean).join(" · ");
  });

  async function refresh() {
    try {
      session ??= await getSession();
      if (inside) {
        overview = await getOverview();
        setServerTime(overview.now_ms);
      }
      failures = 0;
    } catch (e) {
      if (e instanceof HttpError && e.status === 401) {
        session = undefined;
        overview = undefined;
      } else {
        failures += 1;
      }
    }
  }

  $effect(runClock);
  $effect(() => {
    void refresh();
    const timer = setInterval(refresh, 3000);
    return () => clearInterval(timer);
  });

  async function leave() {
    await logOut().catch(() => {});
    session = undefined;
    overview = undefined;
    await refresh();
  }
  async function entered() {
    session = undefined;
    await refresh();
  }
</script>

<svelte:window onhashchange={() => (hash = location.hash)} />

{#snippet alarm(title: string, text: string)}
  <section class="alarm" role="alert">
    <Cat size={40} asleep />
    <div>
      <h2>{title}</h2>
      <p>{text}</p>
    </div>
  </section>
{/snippet}

{#snippet alarms()}
  {#if failures > 1}
    {@render alarm(
      "No connection to the recorder",
      "This page cannot reach it. It may still be recording. Check the network, the page tries again by itself.",
    )}
  {:else if stopped}
    {@render alarm(
      "Nothing is being recorded",
      stopped.seen_ms
        ? `The recorder stopped at ${moment(stopped.seen_ms, time.now)}. Restart the computer it runs on, or call the person who set it up. Older recordings can still be played.`
        : "The recorder has not been started yet.",
    )}
  {:else if overview?.recorder.error}
    {@render alarm("The recorder needs help", `${overview.recorder.error}. Call the person who set it up.`)}
  {/if}
{/snippet}

{#if session && !inside}
  <Login app={session.app} onsuccess={entered} />
{:else if session && overview}
  {#if route[0] === "wall"}
    <div class="screen">
      {@render alarms()}
      <Wall {overview} {onlogout} />
    </div>
  {:else}
    <main>
      {@render alarms()}
      {#if camera}
        <CameraView {overview} {camera} {start} {onlogout} />
      {:else if route[0] === "events"}
        <EventList {overview} choice={parseChoice(address[1] ?? "")} {onlogout} />
      {:else}
        <Home {overview} {onlogout} />
      {/if}
    </main>
  {/if}
{:else if failures > 1}
  <main>{@render alarms()}</main>
{/if}

<style>
  main {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    gap: 20px;
    min-height: 100dvh;
    padding: 24px 32px 32px;
  }
  .screen {
    display: flex;
    flex-direction: column;
    height: 100dvh;
  }
  .screen .alarm {
    margin: 10px 10px 0;
  }
  .alarm {
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 18px 22px;
    border-radius: 16px;
    background: var(--ink);
    color: var(--on);
    --behind: var(--ink);
  }
  .alarm :global(svg) {
    color: var(--alarm);
  }
  @media (max-width: 760px) {
    main {
      gap: 14px;
      padding: 14px 16px 16px;
    }
    .alarm {
      padding: 14px 16px;
    }
  }
</style>
