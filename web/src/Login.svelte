<script lang="ts">
  import { HttpError, logIn } from "./api.ts";
  import Cat from "./Cat.svelte";
  import { hindered, logInWithPasskey } from "./passkey.ts";

  let { app, passkeys, onsuccess }: { app: string; passkeys: boolean; onsuccess: () => void } = $props();
  /** Only where it can work, so nobody has to find out. */
  const offered = $derived(passkeys && !hindered());
  let trouble = $state("");
  let name = $state("");
  let password = $state("");
  let code = $state("");
  /** The password was right, and a code from the phone is needed as well. */
  let second = $state(false);
  let error = $state("");
  let busy = $state(false);
  let plain = $state(false);
  let typing = $state(false);
  let field = $state<HTMLInputElement>();
  let digits = $state<HTMLInputElement>();

  async function withPasskey() {
    if (busy) return;
    [busy, error, trouble] = [true, "", ""];
    const done = await logInWithPasskey();
    [busy, trouble] = [false, done.trouble];
    if (done.inside) onsuccess();
  }
  async function submit(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    [error, trouble] = ["", ""];
    try {
      await logIn(name.trim(), password, second ? code : undefined);
      onsuccess();
    } catch (e) {
      const status = e instanceof HttpError ? e.status : 0;
      if (status === 428) {
        second = true;
        return;
      }
      error =
        status === 401
          ? second
            ? "This code does not fit. Each one works once and for half a minute."
            : "Wrong user name or password."
          : status === 423
            ? "Too many wrong codes. Try again in ten minutes."
            : status === 429
              ? "Too many attempts. Wait a moment and try again."
            : "The recorder does not answer. Try again in a moment.";
      // Most mistakes are one letter, so it stays there to be corrected.
      (second ? digits : field)?.select();
    } finally {
      busy = false;
    }
  }
</script>

<main>
  <form class="card" onsubmit={submit}>
    <Cat size={56} asleep={typing && !plain} />
    <div>
      <h1>{app}</h1>
      <p class="mute">{second ? `Now the code that the app on your phone shows for ${app}.` : "Log in to see your cameras."}</p>
    </div>
    {#if second}
      <label>
        Code
        <!-- svelte-ignore a11y_autofocus -->
        <input
          class="input"
          bind:this={digits}
          bind:value={code}
          inputmode="numeric"
          autocomplete="one-time-code"
          maxlength="8"
          placeholder="123 456"
          autofocus
          required
          aria-invalid={error !== ""}
          aria-describedby="misfit"
        />
      </label>
      <p id="misfit" class="red" role="alert">{error}</p>
      <button class="button main" disabled={busy}>{busy ? "Logging in…" : "Log in"}</button>
      <p class="small mute">
        No phone at hand? Somebody who may change everything can switch the code off under Settings, Accounts.
        <button class="back" type="button" onclick={() => ([second, code, error] = [false, "", ""])}>Back</button>
      </p>
    {:else}
      <label>
        User name
        <input class="input" bind:value={name} autocomplete="username" autocapitalize="none" spellcheck="false" required />
      </label>
      <div class="password">
        <label for="password">Password</label>
        <input
          id="password"
          class="input"
          bind:this={field}
          bind:value={password}
          type={plain ? "text" : "password"}
          autocomplete="current-password"
          autocapitalize="none"
          spellcheck="false"
          required
          aria-invalid={error !== ""}
          aria-describedby="wrong"
          onfocus={() => (typing = true)}
          onblur={() => (typing = false)}
        />
        <button type="button" aria-label="{plain ? 'Hide' : 'Show'} the password" onclick={() => (plain = !plain)}>
          {plain ? "Hide" : "Show"}
        </button>
        <p id="wrong" class="red" role="alert">{error}</p>
      </div>
      <button class="button main" disabled={busy}>{busy ? "Logging in…" : "Log in"}</button>
      {#if offered}
        <button class="button key" type="button" disabled={busy} onclick={withPasskey}>Log in with a passkey</button>
        <p class="red" id="trouble" role="alert">{trouble}</p>
      {/if}
      <p class="small mute">Forgot it? The person who set up the recorder can give you a new one.</p>
    {/if}
  </form>
</main>

<style>
  main {
    display: grid;
    place-items: center;
    min-height: 100dvh;
    padding: 16px;
  }
  form {
    display: grid;
    gap: 18px;
    width: min(100%, 380px);
    padding: 32px;
    --behind: var(--card);
  }
  label {
    display: grid;
    gap: 6px;
    font-weight: 500;
  }
  label .input {
    font-weight: 400;
  }
  .password {
    position: relative;
    display: grid;
    gap: 6px;
  }
  .password .input {
    padding-right: 76px;
  }
  .input[aria-invalid="true"] {
    border-color: var(--red);
  }
  .password button {
    position: absolute;
    top: 29px;
    right: 1px;
    height: 44px;
    padding: 0 14px;
    border: 0;
    border-radius: 12px;
    background: none;
    font-weight: 500;
    cursor: pointer;
  }
  #misfit {
    margin: -10px 0 0;
  }
  #misfit:empty {
    display: none;
  }
  .back {
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }
  .key {
    height: 46px;
    margin-top: -8px;
    font-size: 16px;
  }
  #trouble {
    margin: -8px 0 0;
  }
  #trouble:empty,
  #wrong:empty {
    display: none;
  }
  .main {
    height: 46px;
    font-size: 16px;
  }
</style>
