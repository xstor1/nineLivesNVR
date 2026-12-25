<script lang="ts">
  /** Sets up an app on the phone whose codes are then needed to log in, or ends that. */
  import type { General } from "./settings.ts";
  import { offerCode, type PhoneKey, removeCode, sentence, setCode } from "./setup.ts";

  let { onchanged }: { onchanged: (now: General, done: string) => void } = $props();

  let dialog = $state<HTMLDialogElement>();
  let name = $state("");
  let on = $state(false);
  let offer = $state.raw<PhoneKey>();
  let code = $state("");
  let problem = $state("");
  let busy = $state(false);

  export function open(person: string, has: boolean) {
    [name, on, offer, code, problem] = [person, has, undefined, "", ""];
    dialog?.showModal();
    if (!has) void start();
  }
  async function start() {
    const person = name;
    try {
      const made = await offerCode(person);
      // The box may show somebody else by now.
      if (name === person) offer = made;
    } catch (e) {
      if (name === person) problem = sentence(e);
    }
  }
  async function act(change: () => Promise<General>, done: string) {
    if (busy) return;
    const person = name;
    [busy, problem] = [true, ""];
    try {
      onchanged(await change(), done);
      if (name === person) dialog?.close();
    } catch (e) {
      if (name === person) problem = sentence(e);
    }
    busy = false;
  }
  // Nobody needs to find the key in the page later.
  const forget = () => ([offer, code] = [undefined, ""]);
</script>

<dialog bind:this={dialog} class="card" aria-labelledby="code" onclose={forget}>
  {#if on}
    <h2 id="code">Log in without a code?</h2>
    <p class="mute">
      {name} then needs only the password. Do this if the phone is lost, and set up the new one afterwards. {name} is logged out in all other
      browsers.
    </p>
    {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
    <div class="row">
      <button class="button" type="button" onclick={() => dialog?.close()}>Keep the code</button>
      <button class="button main" type="button" disabled={busy} onclick={() => act(() => removeCode(name), `${name} needs no code any more.`)}
        >Switch off</button
      >
    </div>
  {:else}
    <form
      onsubmit={(e) => {
        e.preventDefault();
        const { key } = offer ?? {};
        if (key) void act(() => setCode(name, key, code), `${name} needs a code from the phone to log in now.`);
      }}
    >
      <h2 id="code">A code from the phone for {name}</h2>
      <p class="mute">
        A stolen password is then not enough. Scan this on {name}'s phone with an app for such codes, such as Google Authenticator, 2FAS or the
        passwords of an iPhone.
      </p>
      {#if offer}
        <svg viewBox="-3 -3 {offer.size + 6} {offer.size + 6}" role="img" aria-label="Code to scan with the phone" shape-rendering="crispEdges">
          <rect x="-3" y="-3" width="100%" height="100%" fill="#fff" />
          <path d={offer.path} fill="#000" />
        </svg>
        <p class="small mute">On this phone, <a href={offer.address}>open the app</a>. To type it in: <code>{offer.key.replace(/(.{4})(?=.)/g, "$1 ")}</code></p>
        <label>
          The code that the app shows now
          <input class="input" inputmode="numeric" autocomplete="off" maxlength="8" placeholder="123 456" bind:value={code} />
        </label>
      {/if}
      {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
      <div class="row">
        <button class="button" type="button" onclick={() => dialog?.close()}>Cancel</button>
        <button class="button main" type="submit" disabled={busy || !offer || !code.trim()}>Switch on</button>
      </div>
    </form>
  {/if}
</dialog>

<style>
  dialog {
    width: min(440px, 100% - 32px);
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
  svg {
    display: block;
    width: 200px;
    margin: 0 auto 14px;
    border-radius: 10px;
  }
  a {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  code {
    overflow-wrap: anywhere;
    user-select: all;
  }
  label {
    display: grid;
    gap: 6px;
    margin-bottom: 14px;
    font-weight: 500;
  }
  .input {
    font-weight: 400;
    letter-spacing: 0.08em;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 6px;
  }
</style>
