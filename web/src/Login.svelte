<script lang="ts">
  import { HttpError, logIn } from "./api.ts";
  import Cat from "./Cat.svelte";

  let { app, onsuccess }: { app: string; onsuccess: () => void } = $props();
  let name = $state("");
  let password = $state("");
  let error = $state("");
  let busy = $state(false);
  let plain = $state(false);
  let typing = $state(false);
  let field = $state<HTMLInputElement>();

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      await logIn(name.trim(), password);
      onsuccess();
    } catch (e) {
      const status = e instanceof HttpError ? e.status : 0;
      error =
        status === 401
          ? "Wrong user name or password."
          : status === 429
            ? "Too many attempts. Wait a moment and try again."
            : "The recorder does not answer. Try again in a moment.";
      // Most mistakes are one letter, so it stays there to be corrected.
      field?.select();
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
      <p class="mute">Log in to see your cameras.</p>
    </div>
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
    <p class="small mute">Forgot it? The person who set up the recorder can give you a new one.</p>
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
  #wrong:empty {
    display: none;
  }
  .main {
    height: 46px;
    font-size: 16px;
  }
</style>
