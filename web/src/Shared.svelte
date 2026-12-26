<script lang="ts">
  /** One video for somebody who got a link and has no login. */
  import { getShared, HttpError, type SharedExport, sharedUrl } from "./api.ts";
  import Cat from "./Cat.svelte";
  import { detailsOf, nameOfFile, titleOf } from "./exports.ts";
  import { moment } from "./time.ts";

  let { token }: { token: string } = $props();

  let shared = $state.raw<SharedExport>();
  let problem = $state("");
  let broken = $state(false);
  const now = Date.now();

  $effect(() => {
    [shared, problem, broken] = [undefined, "", false];
    getShared(token).then(
      (found) => (shared = found),
      (e) =>
        (problem =
          e instanceof HttpError && e.status === 404
            ? "This link does not work any more. Ask for a new one."
            : "The video cannot be loaded right now. Try again in a moment."),
    );
  });
</script>

<main>
  <section class="card">
    {#if shared}
      {#if broken}
        <p class="mute empty">This browser cannot play it. Download it and open it in a video player.</p>
      {:else}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          controls
          playsinline
          preload="metadata"
          poster={shared.picture ? sharedUrl(token, "picture") : undefined}
          src={sharedUrl(token, "video.mp4")}
          onerror={() => (broken = true)}
        ></video>
      {/if}
      <div class="text">
        <div>
          <h1>{titleOf(shared)}</h1>
          <p class="mute">{detailsOf(shared, now)}</p>
          <p class="small mute">The link works until {moment(shared.until_ms, now)}.</p>
        </div>
        <a class="button main" href="{sharedUrl(token, "video.mp4")}?download=1" download={nameOfFile(shared)}>Download</a>
      </div>
    {:else}
      <div class="empty mute">
        <Cat size={56} asleep={problem !== ""} />
        <p role="status">{problem || "Loading…"}</p>
      </div>
    {/if}
  </section>
</main>

<style>
  main {
    display: grid;
    align-items: center;
    min-height: 100dvh;
    padding: 16px;
  }
  section {
    width: min(960px, 100%);
    margin: 0 auto;
    overflow: hidden;
  }
  video {
    display: block;
    width: 100%;
    max-height: calc(100dvh - 200px);
    background: #000;
  }
  .text {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 20px 24px;
  }
  h1 {
    margin: 0 0 4px;
    font-size: 20px;
    overflow-wrap: anywhere;
  }
  p {
    margin: 0;
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: 16px;
    padding: 72px 16px;
    text-align: center;
  }
</style>
