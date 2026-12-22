<script lang="ts">
  import { getOverview, getSession, HttpError, logOut, type Overview, type Session } from "./api.ts";
  import Live from "./Live.svelte";
  import Login from "./Login.svelte";
  import Recordings from "./Recordings.svelte";
  import { t } from "./text.ts";

  let session = $state<Session>();
  let overview = $state<Overview>();
  let reachable = $state(true);
  let hash = $state(location.hash);

  // `#recordings/CAMERA/TIME`, so that a moment can be bookmarked or sent.
  const route = $derived(hash.slice(1).split("/"));
  const page = $derived(route[0] === "recordings" ? "recordings" : "live");
  const inside = $derived(session !== undefined && (!session.login_required || session.user !== null));

  async function refresh() {
    try {
      if (!session) {
        session = await getSession();
        document.title = session.app;
      }
      if (inside) overview = await getOverview();
      reachable = true;
    } catch (e) {
      if (e instanceof HttpError && e.status === 401) {
        session = undefined;
        overview = undefined;
      } else {
        reachable = false;
      }
    }
  }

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

{#if !reachable}
  <p class="alarm" role="alert">{t.serverDown}</p>
{/if}

{#if session && !inside}
  <Login app={session.app} onsuccess={entered} />
{:else if session && overview}
  <header>
    <strong>{session.app}</strong>
    <nav>
      <a href="#live" aria-current={page === "live" ? "page" : undefined}>{t.live}</a>
      <a href="#recordings" aria-current={page === "recordings" ? "page" : undefined}>{t.recordings}</a>
    </nav>
    <span class="space">{Math.round(overview.recorder.free_bytes / 1e9)} GB {t.free}</span>
    {#if session.login_required}
      <button onclick={leave}>{t.logout}</button>
    {/if}
  </header>
  {#if !overview.recorder.running}
    <p class="alarm" role="alert">{t.recorderDown}</p>
  {:else if overview.recorder.error}
    <p class="alarm" role="alert">{overview.recorder.error}</p>
  {/if}
  <main>
    {#if page === "live"}
      <Live cameras={overview.cameras} />
    {:else}
      <Recordings cameras={overview.cameras} camera={route[1]} time={Number(route[2]) || undefined} />
    {/if}
  </main>
{/if}

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 1.25rem;
    padding: 0.6rem 1rem;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }
  nav {
    display: flex;
    gap: 0.25rem;
  }
  a {
    color: var(--text);
    text-decoration: none;
    padding: 0.45rem 0.8rem;
    border-radius: 6px;
  }
  a[aria-current] {
    background: var(--bg);
    color: var(--accent);
    font-weight: 600;
  }
  .space {
    margin-left: auto;
    color: var(--quiet);
    font-variant-numeric: tabular-nums;
  }
  .alarm {
    margin: 0;
    padding: 0.6rem 1rem;
    background: var(--bad);
    color: light-dark(#fff, #1b0d0a);
    font-weight: 600;
  }
  main {
    padding: 1rem;
  }
</style>
