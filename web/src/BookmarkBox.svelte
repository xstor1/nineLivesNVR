<script lang="ts">
  /** Asks what is to be remembered about a moment. */
  import { addBookmark } from "./api.ts";
  import { LONGEST_TEXT } from "./bookmarks.ts";
  import { sentence } from "./setup.ts";
  import { when } from "./time.ts";

  interface Props {
    camera: string;
    title: string;
    at: number;
    now: number;
    onadded: () => void;
    onclose: () => void;
  }
  let { camera, title, at, now, onadded, onclose }: Props = $props();

  let text = $state("");
  let busy = $state(false);
  let problem = $state("");
  let dialog = $state<HTMLDialogElement>();
  $effect(() => dialog?.showModal());

  async function add(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    try {
      await addBookmark(camera, text, at);
      onadded();
      dialog?.close();
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
</script>

<dialog bind:this={dialog} class="card" aria-labelledby="marking" {onclose}>
  <form onsubmit={add}>
    <h2 id="marking">Bookmark</h2>
    <p class="mute">{title} {when(at, now)}</p>
    <!-- svelte-ignore a11y_autofocus -->
    <input class="input" aria-label="What happened" placeholder="What happened, if you like" maxlength={LONGEST_TEXT} autofocus bind:value={text} />
    <p class="small mute">Kept as long as an event. To keep a part for good, save it with the arrow at the top.</p>
    {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
    <div class="row">
      <button class="button" type="button" onclick={() => dialog?.close()}>Cancel</button>
      <button class="button main" type="submit" disabled={busy}>Add</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    width: min(420px, 100% - 32px);
    padding: 24px;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  form {
    display: grid;
    gap: 14px;
  }
  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
