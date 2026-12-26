<script lang="ts">
  /** Adding a camera or changing one. */
  import { untrack } from "svelte";
  import type { Overview } from "./api.ts";
  import { missesTrucks, type ObjectName, OBJECTS } from "./events.ts";
  import Days from "./Days.svelte";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { mayLeave, menu, nothing } from "./menu.svelte.ts";
  import {
    aboutNearby,
    addCamera,
    advice,
    type CameraSetup,
    changeCamera,
    choose,
    codecName,
    type Form,
    formOf,
    findStreams,
    type Found,
    getSetup,
    groupsOf,
    hostOfNearby,
    lookAround,
    type Nearby,
    patchOf,
    removeCamera,
    type Seen,
    sentence,
    type Setup,
    shortName,
    type Trial,
    tryCamera,
    turning,
    usualPort,
  } from "./setup.ts";
  import { time } from "./now.svelte.ts";
  import { heard, offered, OWN_EVENTS, type OwnEvent } from "./own.ts";
  import { meaning, read } from "./settings.ts";
  import Switch from "./Switch.svelte";

  interface Props {
    overview: Overview;
    /** Missing for a new camera. */
    name?: string;
    onsaved: () => Promise<void>;
  }
  let { overview, name, onsaved }: Props = $props();

  let setup = $state.raw<Setup>();
  let camera = $state.raw<CameraSetup>();
  let form = $state<Form>();
  let before = $state.raw<Form>();
  let problem = $state("");
  let busy = $state(false);
  /** The short name follows the title until somebody writes one. */
  let ownName = $state(false);
  let newGroup = $state("");
  let removing = $state<HTMLDialogElement>();

  getSetup().then(
    (s) => {
      camera = s.cameras.find((c) => c.name === name);
      if (name && !camera) return void (problem = "This camera does not exist any more.");
      before = formOf(camera, s.defaults);
      form = formOf(camera, s.defaults);
      setup = s;
      host = hostOf(form.main);
    },
    (e) => (problem = sentence(e)),
  );

  const taken = $derived((setup?.cameras ?? []).map((c) => c.name));
  const groups = $derived([...new Set([...groupsOf(setup?.cameras ?? []).map((g) => g.name), ...(form?.groups ?? [])])]);
  const patch = $derived(form && before ? patchOf({ ...form, name: nameNow() }, before, !name) : {});
  const changed = $derived(name ? Object.keys(patch).length > 0 : Boolean(form && (form.title || form.main)));
  const title = $derived(name ? (camera?.title ?? name) : "Add camera");
  function nameNow() {
    if (!form || name) return name ?? "";
    return ownName ? form.name.trim() : shortName(form.title, taken);
  }

  const usualDays = (days: number | null, otherwise: string) => (days ? String(days) : otherwise);
  /** What counts for this camera in the end. */
  const kept = $derived.by(() => {
    const of = (own: string | undefined, all: number | null | undefined) => (own === "auto" ? "" : own || String(all ?? ""));
    const d = setup?.defaults;
    return {
      keep: of(form?.keep, d?.keep_days),
      motion: of(form?.motion, d?.keep_motion_days),
      events: of(form?.events, d?.keep_events_days),
    };
  });

  const SURE = ["30", "40", "50", "60", "70", "80", "90"];
  const sures = $derived([...new Set([...SURE, ...(form?.sure ? [form.sure] : [])])].sort((a, b) => Number(a) - Number(b)));

  $effect(() => {
    menu.unsaved = () => (changed && !busy ? "Your changes have not been saved. Leave them?" : "");
    return () => void (menu.unsaved = nothing);
  });
  function leave() {
    if (mayLeave("#setup")) location.hash = "setup";
  }

  let host = $state("");
  const hostOf = (address: string) => /^\w+:\/\/([^/:?]+)/.exec(address)?.[1] ?? "";
  let found = $state.raw<Found>();
  let finding = $state(false);
  let findProblem = $state("");
  async function find() {
    if (!form || finding || !host.trim()) return;
    finding = true;
    [found, findProblem] = [undefined, ""];
    try {
      found = await findStreams(host, form, name);
      const { main, sub } = choose(found.streams);
      if (main) [form.main, form.sub] = [main, sub];
      form.turns = found.turns ? String(found.port) : "";
      takePort(found.port);
    } catch (e) {
      findProblem = sentence(e);
    }
    finding = false;
  }

  let nearby = $state.raw<Nearby[]>();
  let looking = $state(false);
  let lookProblem = $state("");
  async function look() {
    if (looking) return;
    looking = true;
    lookProblem = "";
    try {
      nearby = await lookAround();
    } catch (e) {
      lookProblem = sentence(e);
    }
    looking = false;
  }
  untrack(() => !name && void look());
  let userInput = $state<HTMLInputElement>();
  function take(n: Nearby) {
    if (host === hostOfNearby(n)) return;
    host = hostOfNearby(n);
    // What was found belongs to another camera.
    [found, findProblem] = [undefined, ""];
    userInput?.focus();
  }

  const takePort = (port: number) => form && (form.ownPort = String(port) === usualPort(form) ? "" : String(port));
  let asking = $state(false);
  let askProblem = $state("");
  /** Only what it can tell about. The streams stay as they are. */
  async function ask() {
    if (!form || asking) return;
    asking = true;
    askProblem = "";
    try {
      found = await findStreams(hostOf(form.main), form, name);
      takePort(found.port);
    } catch (e) {
      askProblem = sentence(e);
    }
    asking = false;
  }

  let trial = $state.raw<Trial>();
  let trying = $state(false);
  let trialProblem = $state("");
  const connection = $derived(form && [form.main, form.sub, form.username, form.password, form.transport].join("\n"));
  // What was tried no longer counts once the address is another one.
  $effect(() => {
    void connection;
    untrack(() => ([trial, trialProblem] = [undefined, ""]));
  });
  async function attempt() {
    if (!form || trying) return;
    const asked = connection;
    trying = true;
    [trial, trialProblem] = [undefined, ""];
    const { main, sub, username, password, transport } = patch;
    const wanted = Object.fromEntries(
      Object.entries({ main, sub, username, password, transport }).filter(([, v]) => v !== undefined),
    );
    try {
      const seen = await tryCamera(wanted, name);
      if (asked === connection) trial = seen;
    } catch (e) {
      if (asked === connection) trialProblem = sentence(e);
    }
    trying = false;
  }
  /** Pages may show videos from memory, but not from an address with data in it. */
  const video = (picture: string) => (node: HTMLVideoElement) => {
    const bytes = Uint8Array.from(atob(picture), (c) => c.charCodeAt(0));
    const url = URL.createObjectURL(new Blob([bytes], { type: "video/mp4" }));
    node.src = url;
    return () => URL.revokeObjectURL(url);
  };

  function toggle<T>(list: T[], item: T): T[] {
    return list.includes(item) ? list.filter((i) => i !== item) : [...list, item];
  }
  function addGroup() {
    const group = newGroup.trim();
    if (form && group && !form.groups.includes(group)) form.groups.push(group);
    newGroup = "";
  }

  async function save() {
    if (!form || busy) return;
    addGroup();
    if (!form.main.trim()) return void (problem = "Enter the address of the main stream.");
    if (!name && !form.title.trim()) return void (problem = "Give the camera a name.");
    if (form.detect && !form.objects.length) return void (problem = "Choose what to look for, or switch detection off.");
    const days = [form.keep, form.motion, form.events].filter((d) => d && d !== "auto").map(read);
    if (!days.every((d) => d >= 0)) return void (problem = "Days have to be a number.");
    if ([form.fps, form.threshold, form.size].some((v) => v.trim() && Number.isNaN(read(v)))) return void (problem = "The finer settings of detection have to be numbers.");
    if (form.turns && !(Number(form.turns) > 0 && Number(form.turns) < 65536)) return void (problem = "The port for turning has to be a number.");
    if (form.ownPort.trim() && !(Number(form.ownPort) > 0 && Number(form.ownPort) < 65536)) return void (problem = "The port of ONVIF has to be a number.");
    busy = true;
    problem = "";
    try {
      await (name ? changeCamera(name, patch) : addCamera(patch));
      await onsaved();
      location.hash = "setup";
    } catch (e) {
      problem = sentence(e).replace(/^Camera "[^"]*": (.)/, (_, c: string) => c.toUpperCase());
      busy = false;
    }
  }
  async function remove() {
    if (!name || busy) return;
    busy = true;
    try {
      await removeCamera(name);
      await onsaved();
      location.hash = "setup";
    } catch (e) {
      problem = sentence(e);
      busy = false;
    }
    removing?.close();
  }
  const live = $derived(overview.cameras.find((c) => c.name === name));
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("dialog, input, select"))) leave();
  }}
/>

{#snippet stream(what: string, seen: Seen)}
  <figure>
    {#if seen.error !== undefined}
      <div class="picture failed"><p class="red">{seen.error.charAt(0).toUpperCase() + seen.error.slice(1)}.</p></div>
    {:else}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video class="picture" muted playsinline preload="auto" {@attach video(seen.picture)}></video>
    {/if}
    <figcaption>
      <b>{what}</b>
      {#if seen.error === undefined}
        <span class="small mute digits">{seen.width}×{seen.height}, {codecName(seen.codec)}, {seen.fps} pictures/s</span>
      {/if}
    </figcaption>
  </figure>
{/snippet}

<Header {title} top={false}>
  {#snippet lead()}
    <button class="button icon" type="button" aria-label="Back to all cameras" title="Back to all cameras" onclick={leave}>
      <Icon name="back" />
    </button>
  {/snippet}
  {#snippet detail()}
    {#if name}{#if live}<a href="#camera/{name}">Open the camera</a>{:else}Settings{/if}{:else}It is recorded as soon as you save it{/if}
  {/snippet}
</Header>

{#if !form || !setup}
  <p class="mute empty">{problem || "Loading…"}</p>
{:else}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
  >
    <section class="card">
      <h2>Connection</h2>
      {#if !name}
        <div class="field" role="group" aria-label="Cameras in your network">
          Cameras in your network
          {#if nearby?.length}
            <ul class="nearby">
              {#each nearby as n (n.host)}
                {const about = $derived(aboutNearby(n))}
                <li>
                  <button type="button" aria-pressed={host === hostOfNearby(n)} onclick={() => take(n)}>
                    <b>{about.title}</b>
                    <span class="small mute">{[about.more, n.title && `already recorded as ${n.title}`].filter(Boolean).join(" · ")}</span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
          <span class={["small", lookProblem ? "red" : "mute"]} role="status">
            {#if looking}Looking for cameras…
            {:else if lookProblem}{lookProblem}
            {:else if nearby?.length}Choose one and enter its login. Is one missing? Enter its address.
            {:else}No camera has answered. Many do so only with ONVIF switched on, and only in the network of this server. Enter the address yourself.{/if}
            {#if !looking}<button class="again" type="button" onclick={look}>Look again</button>{/if}
          </span>
        </div>
      {/if}
      <label class="field"
        >Address of the camera
        <input
          class="input"
          placeholder="192.168.1.20"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          bind:value={host}
          onkeydown={(e) => {
            if (e.key !== "Enter") return;
            e.preventDefault();
            void find();
          }}
        />
      </label>
      <div class="two">
        <label class="field">User<input class="input" autocomplete="off" autocapitalize="off" spellcheck="false" bind:this={userInput} bind:value={form.username} /></label>
        <label class="field"
          >Password<input
            class="input"
            type="password"
            autocomplete="new-password"
            placeholder={camera?.has_password ? "Unchanged" : ""}
            bind:value={form.password}
          /></label
        >
      </div>
      <div class="find">
        <button class="button" type="button" disabled={finding || !host.trim()} onclick={find}>{finding ? "Asking…" : "Find streams"}</button>
        <span class={["small", findProblem ? "red" : "mute"]} role="status">
          {#if findProblem}{findProblem} You can also enter the streams yourself.
          {:else if found?.streams.length}Found {found.streams.length === 1 ? "one stream" : `${found.streams.length} streams`}{found.turns
              ? ", and the camera can be turned"
              : ""}. The best two are filled in below.
          {:else if found}The camera answers, but offers no stream. Enter it yourself.
          {:else}Most cameras tell their streams themselves (ONVIF). Some want it switched on in their own settings first.{/if}
        </span>
      </div>
      <details open={Boolean(before?.onvifUser) || /ONVIF/.test(findProblem + askProblem)}>
        <summary>Another login for ONVIF</summary>
        <div class="fine">
          <p class="small mute whole">
            Many cameras keep the users for ONVIF apart from the others. Make one in the settings of the camera and enter it here. It is used for finding
            streams, for turning and for what the camera notices itself.
          </p>
          <label class="field"
            >User for ONVIF<input class="input" autocomplete="off" autocapitalize="off" spellcheck="false" placeholder="As above" bind:value={form.onvifUser} /></label
          >
          <label class="field"
            >Password for ONVIF<input
              class="input"
              type="password"
              autocomplete="new-password"
              placeholder={camera?.has_onvif_password ? "Unchanged" : ""}
              bind:value={form.onvifPassword}
            /></label
          >
        </div>
      </details>
      <label class="field"
        >Main stream
        <input class="input" placeholder="rtsp://192.168.1.20/stream1" autocomplete="off" autocapitalize="off" spellcheck="false" bind:value={form.main} />
        <span class="small mute">Recorded exactly as the camera sends it. Besides rtsp://, also rtsps://, rtmp:// and http:// with H.264 or H.265.</span>
      </label>
      <label class="field"
        >Second stream
        <input class="input" placeholder="rtsp://192.168.1.20/stream2" autocomplete="off" autocapitalize="off" spellcheck="false" bind:value={form.sub} />
        <span class="small mute">A smaller picture for detection and the overview, such as 640×480.</span>
      </label>
      <div class="title">
        <span>Can be turned</span>
        <Switch on={form.turns !== ""} label="Can be turned" onchange={(on) => form && Object.assign(form, turning(form, on))} />
      </div>
      {#if form.turns}
        <label class="field narrow"
          >Port for turning (ONVIF)<input class="input" inputmode="numeric" bind:value={form.turns} />
          <span class="small mute">Find streams fills it in. Usually 80, 8000 or 2020.</span></label
        >
      {/if}
      <label class="field narrow"
        >Transport
        <select class="button" bind:value={form.transport}>
          <option value="tcp">TCP, loses nothing</option>
          <option value="udp">UDP, for cameras that need it</option>
        </select>
      </label>
      <div class="title">
        <div class="field">
          Record sound
          <span class="small mute">Whoever may watch this camera can listen, too. In many places people have to be asked first.</span>
        </div>
        <Switch on={form.sound} label="Record sound" onchange={(on) => form && (form.sound = on)} />
      </div>
      <div class="row">
        <button class="button" type="button" disabled={trying || !form.main.trim()} onclick={attempt}
          >{trying ? "Connecting…" : "Try it"}</button
        >
        {#if trialProblem}<p class="small red" role="alert">{trialProblem}</p>{/if}
      </div>
      {#if trial}
        <div class="two" role="status">
          {@render stream("Main stream", trial.main)}
          {#if trial.sub}{@render stream("Second stream", trial.sub)}{/if}
        </div>
        {#each advice(trial, form.sound) as text (text)}<p class="small">{text}</p>{/each}
      {/if}
    </section>

    <section class="card">
      <h2>Name</h2>
      <div class="two">
        <label class="field">Name<input class="input" placeholder="Front gate" maxlength="100" bind:value={form.title} /></label>
        {#if name}
          <div class="field">
            Short name
            <p class="fixed">{name}</p>
          </div>
        {:else}
          <label class="field"
            >Short name<input
              class="input"
              autocapitalize="off"
              spellcheck="false"
              maxlength="64"
              value={form.title || ownName ? nameNow() : ""}
              oninput={(e) => {
                if (!form) return;
                form.name = e.currentTarget.value;
                ownName = form.name !== "";
              }}
            /></label
          >
        {/if}
      </div>
      <p class="small mute">
        {name ? "Recordings are stored under the short name, so it cannot change." : "Recordings are stored under the short name. It cannot change later."}
      </p>
      <div class="field" role="group" aria-label="Groups">
        Groups
        <div class="chips">
          {#each groups as g (g)}
            <button
              class={["button", form.groups.includes(g) && "main"]}
              type="button"
              aria-pressed={form.groups.includes(g)}
              onclick={() => form && (form.groups = toggle(form.groups, g))}>{g}</button
            >
          {/each}
          <input
            class="input new"
            aria-label="New group"
            placeholder="New group"
            maxlength="60"
            bind:value={newGroup}
            onkeydown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              addGroup();
            }}
          />
          {#if newGroup.trim()}<button class="button" type="button" onclick={addGroup}>Add</button>{/if}
        </div>
      </div>
    </section>

    <section class="card">
      <div class="title">
        <h2>Detection</h2>
        <Switch
          on={form.detect && Boolean(form.sub.trim()) && setup.defaults.detect}
          disabled={!form.sub.trim() || !setup.defaults.detect}
          label="Detection"
          onchange={(on) => form && (form.detect = on)}
        />
      </div>
      {#if !setup.defaults.detect}
        <p class="mute">It is switched off for all cameras in the <a class="link" href="#settings/detection">settings</a>.</p>
      {:else if !form.sub.trim()}
        <p class="mute">Enter the second stream to detect people, cars and animals.</p>
      {:else if !form.detect}
        <p class="mute">Nothing is looked for. The camera is still recorded.</p>
      {:else}
        <div class="field" role="group" aria-label="What to look for">
          What to look for
          <div class="chips">
            {#each Object.entries(OBJECTS) as [object, [, many]] (object)}
              {const on = $derived(form.objects.includes(object as ObjectName))}
              <button
                class={["button", on && "main"]}
                type="button"
                aria-pressed={on}
                onclick={() => form && (form.objects = toggle(form.objects, object as ObjectName))}>{many}</button
              >
            {/each}
          </div>
          {#if missesTrucks(form.objects)}<span class="small mute">Vans and pickups are often taken for trucks. Choose trucks as well to miss none.</span>{/if}
        </div>
        <label class="field narrow"
          >How sure it has to be
          <select class="button" bind:value={form.sure}>
            <option value="">Usual</option>
            {#each sures as s (s)}<option value={s}>{s} %</option>{/each}
          </select>
          <span class="small mute">More means fewer mistakes, but also fewer people found.</span>
        </label>
        {#if setup.defaults.recognise}
          <div class="title">
            <div class="field">
              Faces, pets and number plates
              <span class="small mute">Switch it off where nobody comes close enough, it saves power.</span>
            </div>
            <Switch on={form.recognise} label="Faces, pets and number plates" onchange={(on) => form && (form.recognise = on)} />
          </div>
        {/if}
        {#if !form.turns}
          <div class="title">
            <div class="field">
              Tell when it is covered or turned
              <span class="small mute">It learns for a day what this camera usually shows.</span>
            </div>
            <Switch on={form.watched} label="Tell when it is covered or turned" onchange={(on) => form && (form.watched = on)} />
          </div>
        {/if}
        <details>
          <summary>Finer settings</summary>
          <div class="fine">
            <label class="field"
              >Pictures per second<input class="input" inputmode="decimal" placeholder={String(setup.defaults.fps)} bind:value={form.fps} />
              <span class="small mute">More follows fast movement better and needs more power.</span></label
            >
            <label class="field"
              >Change that counts as motion<input
                class="input"
                inputmode="decimal"
                placeholder={String(setup.defaults.motion_threshold)}
                bind:value={form.threshold}
              />
              <span class="small mute">In brightness, up to 200. Less notices more, also rain.</span></label
            >
            <label class="field"
              >Smallest object, in % of the picture<input
                class="input"
                inputmode="decimal"
                placeholder={String(Math.round(setup.defaults.min_size * 1000) / 10)}
                bind:value={form.size}
              />
              <span class="small mute">Its longer side. Leaves out what is far away, such as a street.</span></label
            >
          </div>
        </details>
        {#if name && live?.detect}
          <p class="small"><a class="link" href="#zones/{name}">Draw zones and areas to ignore</a></p>
        {/if}
      {/if}
    </section>

    <section class="card">
      <h2>What the camera notices itself</h2>
      <p class="mute">
        Some notice things without help: that somebody rings, that a contact opens which is wired to them, that a person comes. Each time becomes a
        bookmark, which is kept like an event, and notifications can tell you at once.
      </p>
      <div class="field" role="group" aria-label="What to ask for">
        What to ask for
        <div class="chips">
          {#each Object.entries(OWN_EVENTS) as [event, title] (event)}
            {const on = $derived(form.own.includes(event as OwnEvent))}
            <button
              class={["button", on && "main"]}
              type="button"
              aria-pressed={on}
              onclick={() => form && (form.own = toggle(form.own, event as OwnEvent))}>{title}</button
            >
          {/each}
        </div>
      </div>
      <div class="find">
        <button class="button" type="button" disabled={asking || finding || !hostOf(form.main)} onclick={ask}>{asking ? "Asking…" : "Ask what it can tell"}</button>
        <span class={["small", askProblem ? "red" : "mute"]} role="status">
          {#if askProblem}{askProblem}
          {:else if found}{offered(found.own_events)}
          {:else if live?.own_events && before?.own.length}{heard(live.own_events, time.now)}
          {:else}The camera has to be connected and speak ONVIF.{/if}
        </span>
      </div>
      {#if form.own.length}
        <label class="field narrow"
          >Port of ONVIF<input class="input" inputmode="numeric" placeholder={usualPort(form)} bind:value={form.ownPort} />
          <span class="small mute">Asking the camera fills it in. Usually 80, 8000 or 2020.</span></label
        >
      {/if}
    </section>

    <section class="card">
      <h2>Recordings</h2>
      <div class="field">
        All recordings
        <Days label="All recordings" bind:value={form.keep} auto="auto" usual="As usual" first={usualDays(setup.defaults.keep_days, "14")} />
      </div>
      {#if form.detect || !name}
        <div class="field">
          With events
          <Days label="With events" bind:value={form.events} auto="auto" autoLabel="Same" usual="As usual" first={usualDays(setup.defaults.keep_events_days, "30")} />
        </div>
        <div class="field">
          With motion
          <Days label="With motion" bind:value={form.motion} auto="auto" autoLabel="Same" usual="As usual" first={usualDays(setup.defaults.keep_motion_days, "14")} />
        </div>
      {/if}
      <p class="small mute">{meaning(kept)} <a class="link" href="#settings/recordings">Change for all cameras</a></p>
    </section>

    {#if problem}<p class="card problem red" role="alert">{problem}</p>{/if}
    <div class="row end">
      {#if name}<button class="button first" type="button" onclick={() => removing?.showModal()}>Remove camera</button>{/if}
      <button class="button" type="button" onclick={leave}>Cancel</button>
      <button class="button main" type="submit" disabled={busy || !changed}>{busy ? "Saving…" : name ? "Save" : "Add camera"}</button>
    </div>
  </form>
{/if}

<dialog bind:this={removing} class="card" aria-labelledby="removing">
  <h2 id="removing">Remove {title}?</h2>
  <p class="mute">
    It is no longer recorded or shown. Its recordings and events stay until they are old enough to be deleted, and come back
    if you add a camera with the short name <code>{name}</code>.
  </p>
  <div class="row end">
    <button class="button" type="button" onclick={() => removing?.close()}>Keep</button>
    <button class="button main" type="button" disabled={busy} onclick={remove}>Remove</button>
  </div>
</dialog>

<style>
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
    max-width: 860px;
  }
  section {
    display: grid;
    gap: 18px;
    padding: 20px 24px 24px;
  }
  .find {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .find button {
    flex: none;
  }
  .nearby {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(230px, 100%), 1fr));
    gap: 8px;
    width: 100%;
    max-height: 312px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  .nearby button {
    display: grid;
    align-content: center;
    gap: 2px;
    width: 100%;
    height: 100%;
    min-height: 56px;
    padding: 8px 14px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--card);
    color: var(--ink);
    text-align: left;
    overflow-wrap: anywhere;
    cursor: pointer;
  }
  .nearby button:hover {
    border-color: var(--edge);
  }
  .nearby button[aria-pressed="true"] {
    border-color: var(--ink);
    box-shadow: inset 0 0 0 1px var(--ink);
  }
  .nearby b {
    font-weight: 500;
  }
  .again {
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }
  .fine {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 16px 24px;
    padding-top: 14px;
  }
  .whole {
    grid-column: 1 / -1;
  }
  summary {
    font-weight: 500;
    cursor: pointer;
  }
  .field {
    display: grid;
    align-content: start;
    gap: 6px;
    font-weight: 500;
  }
  .field .small {
    font-weight: 400;
  }
  .narrow {
    max-width: 340px;
  }
  .fixed {
    padding: 11px 0;
    font-weight: 400;
    overflow-wrap: anywhere;
  }
  .two {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px;
  }
  select.button {
    justify-items: start;
    text-align: left;
  }
  .title,
  .row,
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .title {
    justify-content: space-between;
    min-height: 44px;
    margin: -9px 0;
  }
  .row p {
    flex: 1;
  }
  .new {
    width: 150px;
    height: 44px;
  }
  figure {
    min-width: 0;
    margin: 0;
  }
  figcaption {
    display: grid;
    padding-top: 8px;
  }
  figcaption b {
    font-weight: 500;
  }
  .picture {
    display: block;
    width: 100%;
    aspect-ratio: 16 / 9;
    border-radius: 12px;
    background: var(--fill);
    object-fit: contain;
  }
  .failed {
    display: grid;
    place-content: center;
    padding: 16px;
    text-align: center;
  }
  .link {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .problem {
    padding: 12px 16px;
  }
  .end {
    justify-content: flex-end;
  }
  .first {
    margin-right: auto;
  }
  .empty {
    padding: 72px 16px;
    text-align: center;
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
  dialog h2 {
    margin-bottom: 14px;
  }
  dialog .row {
    padding-top: 20px;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
    .two {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
