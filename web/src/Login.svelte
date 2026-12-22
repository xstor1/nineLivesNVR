<script lang="ts">
  import { HttpError, logIn } from "./api.ts";
  import { t } from "./text.ts";

  let { app, onsuccess }: { app: string; onsuccess: () => void } = $props();
  let name = $state("");
  let password = $state("");
  let error = $state("");
  let busy = $state(false);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      await logIn(name, password);
      onsuccess();
    } catch (e) {
      error = e instanceof HttpError && e.status === 401 ? t.wrongLogin : t.serverDown;
      password = "";
    } finally {
      busy = false;
    }
  }
</script>

<form onsubmit={submit}>
  <h1>{app}</h1>
  <label>{t.name}<input bind:value={name} autocomplete="username" autocapitalize="none" required /></label>
  <label>
    {t.password}
    <input type="password" bind:value={password} autocomplete="current-password" required />
  </label>
  <button disabled={busy}>{t.login}</button>
  <p role="alert">{error}</p>
</form>

<style>
  form {
    display: grid;
    gap: 0.9rem;
    width: min(20rem, 100% - 2rem);
    margin: 18vh auto 0;
  }
  h1 {
    margin: 0;
    font-size: 1.4rem;
  }
  label {
    display: grid;
    gap: 0.25rem;
  }
  p {
    margin: 0;
    min-height: 1.5em;
    color: var(--bad);
  }
</style>
