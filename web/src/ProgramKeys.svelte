<script lang="ts">
  /** Keys with which a doorbell, an alarm or a script may ask, instead of the password of a person. */
  import { sightOf } from "./accounts.ts";
  import { addKey, deleteKey, getKeys, type Overview } from "./api.ts";
  import { addresses, allows, example, type ProgramKey, switchExample } from "./bookmarks.ts";
  import CameraChoice from "./CameraChoice.svelte";
  import { copyText } from "./copy.ts";
  import { time } from "./now.svelte.ts";
  import { sentence } from "./setup.ts";
  import Switch from "./Switch.svelte";
  import { moment } from "./time.ts";

  let { overview }: { overview: Overview } = $props();

  let keys = $state.raw<ProgramKey[]>();
  let name = $state("");
  let reads = $state(false);
  let switches = $state(false);
  let cameras = $state<string[] | null>(null);
  let busy = $state(false);
  let problem = $state("");
  /** It is shown once. */
  let made = $state.raw<{ name: string; key: string; camera: string; switches: boolean }>();
  let copied = $state("");
  /** The address that was copied. */
  let which = $state("");
  let leaving = $state<string>();
  let asking = $state<HTMLDialogElement>();

  const load = async () => (keys = await getKeys());
  load().catch((e) => (problem = sentence(e)));

  async function act(work: () => Promise<void>) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      await work();
      await load();
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
  function add(event: SubmitEvent) {
    event.preventDefault();
    void act(async () => {
      const camera = cameras?.[0] ?? overview.cameras[0]?.name ?? "gate";
      const key = await addKey(name, reads, switches, cameras);
      made = { name: name.trim(), key, camera, switches };
      [name, reads, switches, cameras, copied] = ["", false, false, null, ""];
    });
  }
  async function copy(text: string, what: string, address = "") {
    which = address;
    copied = (await copyText(text)) ? `${what} copied.` : "This browser does not allow copying here. Select the text instead.";
  }
  let shown = $state("");
  const camera = $derived(overview.cameras.find((c) => c.name === shown) ?? overview.cameras[0]);
  /** Only a program that may read can use them. */
  const useful = $derived(!!keys?.some((k) => k.reads));
  const command = $derived(
    !made ? "" : made.switches ? switchExample(location.origin, made.key) : example(location.origin, made.key, made.camera),
  );
</script>

<section class="card">
  <h2>Keys for other programs</h2>
  <p class="mute">
    A doorbell, an alarm or a script can mark a moment in the recording. With a key it needs no password of a person, and it can
    be taken away again.
  </p>
  {#if keys?.length}
    <ul>
      {#each keys as k (k.name)}
        <li>
          <span class="who">
            {k.name}
            <span class="small mute"
              >{allows(k)} · {sightOf(k.cameras, overview.cameras)} · {k.used_ms
                ? `used ${moment(k.used_ms, time.now)}`
                : "not used yet"}</span
            >
          </span>
          <button
            class="button"
            type="button"
            disabled={busy}
            onclick={() => {
              leaving = k.name;
              asking?.showModal();
            }}>Remove</button
          >
        </li>
      {/each}
    </ul>
  {/if}
  {#if made}
    <div class="made" role="status">
      <p><b>The key of {made.name}</b> is shown only now. Copy it to the other program.</p>
      <code>{made.key}</code>
      <p class="small mute">To try it from a terminal:</p>
      <pre>{command}</pre>
      <div class="row">
        <button class="button main" type="button" onclick={() => made && copy(made.key, "Key")}>{copied === "Key copied." ? "Key copied" : "Copy key"}</button>
        <button class="button" type="button" onclick={() => copy(command, "Command")}>{copied === "Command copied." ? "Command copied" : "Copy command"}</button>
        <button class="button" type="button" onclick={() => (made = undefined)}>Done</button>
      </div>
      {#if copied && !which}<p class="small" role="status">{copied}</p>{/if}
    </div>
  {:else}
    <form onsubmit={add}>
      <label class="field"
        >Name of the program<input class="input" autocomplete="off" maxlength="60" placeholder="Doorbell" bind:value={name} /></label
      >
      <div class="choice" role="group" aria-label="What this program may do">
        <button type="button" aria-pressed={!reads} onclick={() => (reads = false)}>Only add bookmarks</button>
        <button type="button" aria-pressed={reads} onclick={() => (reads = true)}>Read as well</button>
      </div>
      <div class="right">
        <span>Switch between home and away</span>
        <Switch on={switches} label="May switch between home and away" onchange={(on) => (switches = on)} />
      </div>
      <CameraChoice cameras={overview.cameras} bind:seen={cameras} />
      <p class="small mute">
        {reads
          ? "It may read all that a person sees who may only watch: pictures, recordings, events and measurements."
          : "It sees nothing, not even what it has marked."}
        {switches ? "It may switch between home and away for everybody, for example an alarm when it is armed." : ""} It can never change settings or delete anything.
      </p>
      {#if problem}<p class="red" role="alert">{problem}</p>{/if}
      <button class="button main" type="submit" disabled={busy || !name.trim() || cameras?.length === 0}>Make a key</button>
    </form>
  {/if}
  {#if useful && camera}
    <div class="addresses">
      <h3>Addresses for programs that may read</h3>
      <p class="small mute">
        In Home Assistant, add the integration “Generic Camera” with the picture and the live video. The username can be anything, the password is the key.
      </p>
      {#if overview.cameras.length > 1}
        <label class="field"
          >Camera<select class="input" value={camera.name} onchange={(e) => (shown = e.currentTarget.value)}>
            {#each overview.cameras as c (c.name)}<option value={c.name}>{c.title}</option>{/each}
          </select></label
        >
      {/if}
      {#each addresses(location.origin, camera.name) as [what, address] (what)}
        <div class="address">
          <span class="who">{what}<code>{address}</code></span>
          <button class="button" type="button" aria-label="Copy the address: {what}" onclick={() => copy(address, "Address", what)}
            >{which === what && copied === "Address copied." ? "Copied" : "Copy"}</button
          >
        </div>
      {/each}
      {#if which && copied !== "Address copied."}<p class="small" role="status">{copied}</p>{/if}
    </div>
  {/if}
</section>

<dialog bind:this={asking} class="card" aria-labelledby="removing">
  <h2 id="removing">Remove the key of {leaving}?</h2>
  <p class="mute">The program is refused from then on. What it has marked stays.</p>
  <div class="row end">
    <button class="button" type="button" onclick={() => asking?.close()}>Keep</button>
    <button
      class="button main"
      type="button"
      onclick={() => {
        asking?.close();
        const gone = leaving;
        if (gone) void act(() => deleteKey(gone));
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
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 64px;
    border-bottom: 1px solid var(--line);
  }
  li:last-child {
    border-bottom: 0;
  }
  .who {
    display: grid;
    flex: 1;
    min-width: 0;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  .who .small {
    font-weight: 400;
  }
  form,
  .made {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 16px;
  }
  .right {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .made {
    gap: 12px;
    padding: 16px;
    border-radius: 12px;
    background: var(--fill);
  }
  .addresses {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
    padding-top: 18px;
    border-top: 1px solid var(--line);
  }
  h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
  }
  select {
    padding-right: 12px;
  }
  .address {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .address code {
    font-weight: 400;
  }
  code,
  pre {
    max-width: 100%;
    margin: 0;
    font-size: 13px;
    user-select: all;
    -webkit-user-select: all;
  }
  code {
    overflow-wrap: anywhere;
  }
  pre {
    overflow-x: auto;
    font-family: ui-monospace, monospace;
    line-height: 20px;
  }
  .field {
    display: grid;
    gap: 6px;
    width: min(340px, 100%);
    font-weight: 500;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .end {
    justify-content: flex-end;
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
  dialog p {
    margin: 12px 0 20px;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
  }
</style>
