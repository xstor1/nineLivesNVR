<script lang="ts">
  /** The devices that log this person in without the password. */
  import { askForPasskey, deviceOf, getPasskeys, hindered, makePasskey, type Passkey, removePasskey, troubleOf } from "./passkey.ts";
  import { Refused, sentence } from "./setup.ts";
  import { fullDay } from "./time.ts";

  let { app, user, onchanged }: { app: string; user: string; onchanged: () => void } = $props();

  const GUIDE = "https://github.com/xstor1/nineLivesNVR/blob/main/docs/guide.md#log-in-with-a-passkey";
  const why = hindered();
  let keys = $state.raw<Passkey[]>();
  let name = $state(deviceOf(navigator.userAgent));
  let password = $state("");
  let problem = $state("");
  let note = $state("");
  let busy = $state(false);
  let leaving = $state<Passkey>();
  let asking = $state<HTMLDialogElement>();

  const told = (e: unknown) => (e instanceof Refused ? sentence(e) : troubleOf(e));
  getPasskeys().then(
    (now) => (keys = now.passkeys),
    (e) => (problem = told(e)),
  );

  async function act(change: () => Promise<{ passkeys: Passkey[] }>, done: string) {
    if (busy) return;
    [busy, problem, note] = [true, "", ""];
    try {
      keys = (await change()).passkeys;
      [password, note] = ["", done];
      onchanged();
    } catch (e) {
      problem = told(e);
      // The window of the browser was closed, or it did not open.
      if (!problem) note = "No passkey was added.";
    }
    busy = false;
  }
  function add(event: SubmitEvent) {
    event.preventDefault();
    const called = name.trim();
    void act(async () => makePasskey(await askForPasskey(password), app, called), `${called} can log you in now.`);
  }
</script>

<section class="card">
  <h2>Passkeys of {user}</h2>
  <p class="mute">
    Log in with your finger, your face or the PIN of your device instead of the password. A passkey cannot be guessed, and no false page can ask
    for it. The password still works.
  </p>
  {#if keys?.length}
    <ul>
      {#each keys as key (key.id)}
        <li>
          <span>{key.name}<small class="mute">{key.host}, since {fullDay(key.made_ms)}</small></span>
          <button
            class="button"
            type="button"
            aria-label="Remove {key.name}"
            disabled={busy}
            onclick={() => {
              leaving = key;
              asking?.showModal();
            }}>Remove</button
          >
        </li>
      {/each}
    </ul>
  {/if}
  {#if why === "address"}
    <p>
      Browsers allow passkeys only where the address begins with https:// and has a name, not numbers. <a href={GUIDE} target="_blank" rel="noreferrer"
        >How to get such an address</a
      >
    </p>
  {:else if why === "browser"}
    <p>This browser does not know passkeys.</p>
  {:else}
    <form onsubmit={add}>
      <input type="text" autocomplete="username" value={user} hidden readonly />
      <div class="two">
        <label class="field">Name of this device<input class="input" autocomplete="off" maxlength="60" bind:value={name} /></label>
        <label class="field">Your password<input class="input" type="password" autocomplete="current-password" bind:value={password} /></label>
      </div>
      <div class="row">
        <button class="button main" type="submit" disabled={busy || !name.trim() || !password}>{busy ? "Waiting…" : "Add a passkey"}</button>
      </div>
    </form>
  {/if}
  {#if problem}<p class="red" role="alert">{problem}</p>{/if}
  {#if note}<p role="status">{note}</p>{/if}
</section>

<dialog bind:this={asking} class="card" aria-labelledby="gone">
  <h2 id="gone">Remove {leaving?.name}?</h2>
  <p class="mute">
    It cannot log you in any more, and you are logged out wherever you used it. Your device still offers the passkey until you delete it there as well.
  </p>
  <div class="row">
    <button class="button" type="button" onclick={() => asking?.close()}>Keep it</button>
    <button
      class="button main"
      type="button"
      disabled={busy}
      onclick={() => {
        const key = leaving;
        asking?.close();
        if (key) void act(() => removePasskey(key.id), `${key.name} was removed.`);
      }}>Remove</button
    >
  </div>
</dialog>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 18px;
    max-width: 860px;
    padding: 20px 24px 24px;
  }
  p {
    margin: 0;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }
  li:last-child {
    border-bottom: 0;
  }
  li span {
    font-weight: 500;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  li .button {
    flex: none;
  }
  small {
    display: block;
    font-weight: 400;
  }
  a {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .two {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 14px;
  }
  .field {
    display: grid;
    gap: 6px;
    font-weight: 500;
  }
  .field .input {
    font-weight: 400;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    padding-top: 16px;
  }
  dialog {
    width: min(440px, 100% - 32px);
    padding: 24px;
    color: inherit;
    box-shadow: var(--shadow);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.4);
  }
  dialog h2,
  dialog p {
    margin-bottom: 14px;
    overflow-wrap: anywhere;
  }
  dialog .row {
    padding: 6px 0 0;
  }
</style>
