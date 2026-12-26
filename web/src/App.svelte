<script lang="ts">
  import { tick } from "svelte";
  import Activity from "./Activity.svelte";
  import Areas from "./Areas.svelte";
  import Bookmarks from "./Bookmarks.svelte";
  import { getOverview, getSession, HttpError, logOut, type Overview, type Session } from "./api.ts";
  import CameraView from "./CameraView.svelte";
  import Cat from "./Cat.svelte";
  import EventList from "./EventList.svelte";
  import Finder from "./Finder.svelte";
  import Keys from "./Keys.svelte";
  import { pagesOf } from "./pages.ts";
  import Exports from "./Exports.svelte";
  import Home from "./Home.svelte";
  import { parseChoice } from "./events.ts";
  import Login from "./Login.svelte";
  import Menu from "./Menu.svelte";
  import ModeBox from "./ModeBox.svelte";
  import { mayLeave, menu } from "./menu.svelte.ts";
  import People from "./People.svelte";
  import { runClock, setServerTime, time } from "./now.svelte.ts";
  import { summary } from "./status.ts";
  import Settings from "./Settings.svelte";
  import Shared from "./Shared.svelte";
  import Setup from "./Setup.svelte";
  import SetupCamera from "./SetupCamera.svelte";
  import SetupFrigate from "./SetupFrigate.svelte";
  import Storage from "./Storage.svelte";
  import System from "./System.svelte";
  import Together from "./Together.svelte";
  import { moment } from "./time.ts";
  import Wall from "./Wall.svelte";

  let session = $state<Session>();
  let overview = $state<Overview>();
  let failures = $state(0);
  /** The server answers, but not to somebody who came through this address. */
  let foreign = $state(false);
  let hash = $state(location.hash);

  // `#camera/NAME` is live, `#camera/NAME/TIME` a moment that can be bookmarked or sent,
  // `#together/TIME?camera=a&camera=b` the same moment of several cameras,
  // `#events?object=dog` a list of events, `#wall?group=Outside&group=Yard` some of the cameras.
  const address = $derived(hash.slice(1).split("?"));
  const route = $derived((address[0] ?? "").split("/"));
  const groups = $derived(new URLSearchParams(address[1]).getAll("group"));
  /** The page that a camera was opened from. */
  let origin = $state("#home");

  history.scrollRestoration = "manual";
  const kind = (hash: string) => /^#(camera|events|wall|activity|people|storage|system|zones|bookmarks|exports|settings|setup|together)/.exec(hash)?.[1] ?? "home";
  let left = { hash: "", y: 0 };
  /** Pages begin at the top, but who comes back from a camera continues where they were. */
  async function moved() {
    const [was, is] = [hash, location.hash];
    // Also the button of the browser goes back, and that cannot be stopped, only undone.
    if (was !== is && !mayLeave(is)) return void history.pushState(null, "", was || "#home");
    const same = kind(was) === kind(is);
    if (!same && kind(is) === "camera") {
      left = { hash: was, y: window.scrollY };
      origin = was || "#home";
    }
    const y = kind(was) === "camera" && left.hash === is ? left.y : 0;
    hash = is;
    if (same) return;
    await tick();
    window.scrollTo(0, y);
  }
  const camera = $derived(
    route[0] === "camera" ? overview?.cameras.find((c) => c.name === route[1]) : undefined,
  );
  /** What the menu marks. A camera belongs to the list of events it was opened from. */
  const page = $derived(route[0] === "together" ? "home" : !camera ? kind(hash) : /^#(events|activity|bookmarks)/.test(origin) ? kind(origin) : "home");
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
      [failures, foreign] = [0, false];
    } catch (e) {
      if (e instanceof HttpError && e.status === 401) {
        session = undefined;
        overview = undefined;
      } else {
        failures += 1;
        foreign = !session && e instanceof HttpError && e.status === 403;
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

<svelte:window
  onhashchange={moved}
  onkeydown={(e) => {
    if (!overview || !inside || document.querySelector("dialog[open]")) return;
    const typing = e.target instanceof HTMLElement && e.target.closest("input, select, textarea");
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") menu.finder = true;
    else if (typing || e.metaKey || e.ctrlKey || e.altKey) return;
    else if (e.key === "/") menu.finder = true;
    else if (e.key === "?") menu.keys = true;
    else return;
    e.preventDefault();
  }}
  onbeforeunload={(e) => menu.unsaved("") && e.preventDefault()} />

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
  {#if foreign}
    {@render alarm(
      "Not at this address",
      "Without a login the page opens only on the computer it runs on, as http://localhost. To use it from other devices, set up a login there first.",
    )}
  {:else if failures > 1}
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

{#if route[0] === "watch"}
  <Shared token={route[1] ?? ""} />
{:else if session && !inside}
  <Login app={session.app} passkeys={session.passkeys} onsuccess={entered} />
{:else if session && overview}
  <Finder {overview} pages={pagesOf(overview, session.watches, session.limited)} camera={camera?.name} />
  <Keys />
  {#if overview.mode && !session.watches}
    <ModeBox mode={overview.mode} onchanged={(mode) => overview && (overview = { ...overview, mode })} />
  {/if}
  {#if route[0] === "wall"}
    <div class="screen">
      {@render alarms()}
      <Wall {overview} {groups} />
    </div>
  {:else}
    <Menu app={session.app} {overview} {page} {onlogout} watches={session.watches} limited={session.limited} />
    <main class="beside">
      {@render alarms()}
      {#if camera}
        <CameraView {overview} {camera} {start} watches={session.watches} context={address[1] ?? ""} {origin} />
      {:else if route[0] === "together"}
        <Together {overview} names={new URLSearchParams(address[1]).getAll("camera")} start={Number(route[1]) || undefined} watches={session.watches} />
      {:else if route[0] === "events"}
        <EventList {overview} watches={session.watches} onseen={refresh} choice={parseChoice(address[1] ?? "")} />
      {:else if route[0] === "activity"}
        <Activity {overview} address={address[1] ?? ""} />
      {:else if route[0] === "people"}
        <People {overview} watches={session.watches} limited={session.limited} />
      {:else if session.limited && ["storage", "system"].includes(route[0] ?? "")}
        <Home {overview} {groups} watches={session.watches} onseen={refresh} />
      {:else if route[0] === "storage"}
        <Storage {overview} />
      {:else if route[0] === "system"}
        <System version={overview.version} watches={session.watches} />
      {:else if route[0] === "bookmarks"}
        <Bookmarks {overview} watches={session.watches} />
      {:else if route[0] === "exports"}
        <Exports {overview} id={route[1]} watches={session.watches} />
      {:else if session.watches && ["setup", "settings", "zones"].includes(route[0] ?? "")}
        {#if route[0] === "settings"}<Settings {overview} part={route[1] ?? "browser"} watches user={session.user} app={session.app} onsaved={refresh} />{:else}<Home {overview} {groups} watches={session.watches} onseen={refresh} />{/if}
      {:else if route[0] === "setup"}
        {#if route[1] === "camera" || route[1] === "new"}
          {#key hash}<SetupCamera {overview} name={route[1] === "new" ? undefined : route[2]} onsaved={refresh} />{/key}
        {:else if route[1] === "frigate"}
          <SetupFrigate {overview} onsaved={refresh} />
        {:else}
          <Setup {overview} onsaved={refresh} />
        {/if}
      {:else if route[0] === "settings"}
        <Settings {overview} part={route[1] ?? ""} user={session.user} app={session.app} onsaved={refresh} />
      {:else if route[0] === "zones"}
        <Areas {overview} camera={route[1]} onsaved={refresh} />
      {:else}
        <Home {overview} {groups} watches={session.watches} onseen={refresh} />
      {/if}
    </main>
  {/if}
{:else if failures > 1 || foreign}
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
  .beside {
    margin-left: var(--side);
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
      padding: 14px 16px calc(var(--tabs) + 16px);
    }
    .alarm {
      padding: 14px 16px;
    }
  }
</style>
