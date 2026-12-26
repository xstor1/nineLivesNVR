<script lang="ts">
  /** Makes a link with which somebody without a login can watch one export, or ends it. */
  import type { Export } from "./api.ts";
  import { reaches, titleOf } from "./exports.ts";
  import { time } from "./now.svelte.ts";
  import { endLink, makeLink, sentence } from "./setup.ts";
  import { moment } from "./time.ts";

  let { onchanged }: { onchanged: () => Promise<void> } = $props();

  let dialog = $state<HTMLDialogElement>();
  let chosen = $state.raw<Export>();
  let days = $state(7);
  let made = $state("");
  let until = $state<number | null>(null);
  let copied = $state("");
  let problem = $state("");
  let busy = $state(false);

  export function open(e: Export) {
    [chosen, until, days, made, copied, problem] = [e, e.link_until_ms, 7, "", "", ""];
    dialog?.showModal();
  }
  async function act(work: (id: string) => Promise<void>) {
    if (!chosen || busy) return;
    const { id } = chosen;
    [busy, problem] = [true, ""];
    try {
      await work(id);
      await onchanged();
    } catch (e) {
      if (chosen?.id === id) problem = sentence(e);
    }
    busy = false;
  }
  const make = () =>
    act(async (id) => {
      const link = await makeLink(id, days);
      // The box may show another one by now.
      if (chosen?.id !== id) return;
      made = `${location.origin}/#watch/${link.token}`;
      [until, copied] = [link.until_ms, ""];
    });
  const end = () =>
    act(async (id) => {
      await endLink(id);
      if (chosen?.id !== id) return;
      [made, until] = ["", null];
    });
  async function copy() {
    // Browsers allow it only over HTTPS and on the same computer.
    copied = await navigator.clipboard.writeText(made).then(
      () => "Copied",
      () => "This browser does not allow copying here. Select the text instead.",
    );
  }
  const DAYS = [
    [1, "1 day"],
    [7, "7 days"],
    [30, "30 days"],
  ] as const;
</script>

<dialog bind:this={dialog} class="card" aria-labelledby="sharing">
  <h2 id="sharing">Share {chosen ? titleOf(chosen) : ""}</h2>
  {#if made}
    <p>Whoever has this link can watch and download this one video{until ? ` until ${moment(until, time.now)}` : ""}. It is shown only now.</p>
    <code>{made}</code>
    <p class="small mute">{reaches(location.hostname)}</p>
    {#if copied && copied !== "Copied"}<p class="small" role="status">{copied}</p>{/if}
  {:else}
    <p class="mute">
      Makes a link for somebody without a login, who sees only this one video and nothing else.
      {#if until}<br />There is a link already, until {moment(until, time.now)}. A new one ends it.{/if}
    </p>
    <div class="choice" role="group" aria-label="How long the link works">
      {#each DAYS as [n, words] (n)}
        <button type="button" aria-pressed={days === n} onclick={() => (days = n)}>{words}</button>
      {/each}
    </div>
  {/if}
  {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
  <div class="row">
    {#if until}<button class="button" type="button" disabled={busy} onclick={end}>End the link</button>{/if}
    <button class="button" type="button" onclick={() => dialog?.close()}>Close</button>
    {#if made}
      <button class="button main" type="button" onclick={copy}>{copied === "Copied" ? "Copied" : "Copy"}</button>
    {:else}
      <!-- svelte-ignore a11y_autofocus -->
      <button class="button main" type="button" autofocus disabled={busy} onclick={make}>Make a link</button>
    {/if}
  </div>
</dialog>

<style>
  dialog {
    width: min(460px, 100% - 32px);
    padding: 24px;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  h2 {
    margin-bottom: 14px;
    overflow-wrap: anywhere;
  }
  p {
    margin: 0 0 14px;
  }
  code {
    display: block;
    margin-bottom: 14px;
    padding: 12px;
    border-radius: 10px;
    background: var(--fill);
    font-size: 13px;
    overflow-wrap: anywhere;
    user-select: all;
  }
  .choice {
    width: fit-content;
  }
  .choice + p {
    margin: 14px 0 0;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 20px;
  }
</style>
