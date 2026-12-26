<script lang="ts">
  /** Everything that can be set for the whole program, and what this browser remembers. */
  import { untrack } from "svelte";
  import { sightOf } from "./accounts.ts";
  import { getStorage, type Overview, type Storage } from "./api.ts";
  import Days from "./Days.svelte";
  import { missesTrucks, type ObjectName, OBJECTS } from "./events.ts";
  import CameraChoice from "./CameraChoice.svelte";
  import CodeBox from "./CodeBox.svelte";
  import Header from "./Header.svelte";
  import KeyList from "./KeyList.svelte";
  import HomeAway from "./HomeAway.svelte";
  import Messages from "./Messages.svelte";
  import Log from "./Log.svelte";
  import Passkeys from "./Passkeys.svelte";
  import ProgramKeys from "./ProgramKeys.svelte";
  import { mayLeave, menu, nothing } from "./menu.svelte.ts";
  import { forEverybody, SETTINGS } from "./pages.ts";
  import { choosePreviews, previews } from "./previews.svelte.ts";
  import { PREVIEWS } from "./previews.ts";
  import { backedUp, copied, formOfGeneral, type General, type GeneralForm, meaning, patchOfGeneral, wrongIn } from "./settings.ts";
  import { getGeneral, removePasskeys, removePerson, saveGeneral, sentence, setPerson } from "./setup.ts";
  import { days, many, size } from "./storage.ts";
  import Switch from "./Switch.svelte";
  import { getTheme, setTheme, THEMES } from "./theme.ts";
  import { clock } from "./time.ts";

  interface Props {
    overview: Overview;
    part: string;
    /** This person may change nothing but this browser. */
    watches?: boolean;
    /** Who is logged in, if anybody has to. */
    user: string | null;
    app: string;
    onsaved: () => Promise<void>;
  }
  let { overview, part, watches = false, user, app, onsaved }: Props = $props();

  const PARTS = $derived(SETTINGS.filter(([name]) => !watches || forEverybody(name)));
  const open = $derived(PARTS.find(([name]) => name === part)?.[0] ?? (watches ? "browser" : "recordings"));

  let general = $state.raw<General>();
  let form = $state<GeneralForm>();
  let problem = $state("");
  let saved = $state(false);
  let busy = $state(false);
  let storage = $state.raw<Storage>();

  function take(now: General) {
    general = now;
    form = formOfGeneral(now);
  }
  if (!untrack(() => watches)) getGeneral().then(take, (e) => (problem = sentence(e)));
  getStorage().then(
    (s) => (storage = s),
    () => {},
  );

  const patch = $derived(form && general ? patchOfGeneral(form, general) : {});
  const changed = $derived(Object.keys(patch).length > 0);
  const restarts = $derived(["detect", "search", "describe", "recognise"].some((s) => Object.keys(patch[s] ?? {}).some((k) => k !== "keep_days")));
  $effect(() => {
    if (changed) saved = false;
  });
  let unsaved = $state(false);
  let planning = $state(false);
  $effect(() => {
    menu.unsaved = (to) => {
      // Other parts of the settings are still the same page, except for a message that is being written.
      const lost = unsaved || planning || (changed && !busy && !to.startsWith("#settings"));
      return lost ? "Your changes have not been saved. Leave them?" : "";
    };
    return () => void (menu.unsaved = nothing);
  });

  // Whether messages arrive, the broker answers and copies are made can change at any time.
  $effect(() => {
    if (open !== "notifications" && open !== "recordings") return;
    const timer = setInterval(async () => {
      const now = document.hidden ? undefined : await getGeneral().catch(() => undefined);
      if (now && general) general = { ...general, notices: now.notices, copies: now.copies, backup: now.backup };
    }, 4000);
    return () => clearInterval(timer);
  });

  async function save() {
    if (!form || busy) return;
    problem = wrongIn(form, general) ?? "";
    if (problem) return;
    busy = true;
    try {
      take(await saveGeneral(patch));
      saved = true;
      void onsaved();
      storage = await getStorage().catch(() => storage);
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
  function undo() {
    if (general) form = formOfGeneral(general);
    problem = "";
  }

  /** How far the disk reaches with what is saved. */
  const lasts = $derived(storage && days(storage, overview.recorder.free_bytes ?? 0));
  const own = $derived(
    storage && general
      ? storage.cameras.filter((c) => c.title !== null && (c.keep_days ?? undefined) !== fixedDays(general?.values.storage?.keep_days)).length
      : 0,
  );
  function fixedDays(keep: "auto" | number | undefined) {
    return typeof keep === "number" ? keep : undefined;
  }

  const SURE = ["30", "40", "50", "60", "70", "80", "90"];
  const sures = (now: string | undefined) => [...new Set([...SURE, ...(now ? [now] : [])])].sort((a, b) => Number(a) - Number(b));
  function look(object: ObjectName) {
    if (!form) return;
    form.objects = form.objects.includes(object) ? form.objects.filter((o) => o !== object) : [...form.objects, object];
  }

  // People are saved at once, because a password does not wait in a form.
  let person = $state("");
  let password = $state("");
  let role = $state<"admin" | "viewer">("viewer");
  let personProblem = $state("");
  let personNote = $state("");
  let coding = $state<CodeBox>();
  /** What a new person may see, and what is being changed for a known one. */
  let sight = $state<string[] | null>(null);
  let limiting = $state<{ name: string; seen: string[] | null }>();
  let limits = $state<HTMLDialogElement>();
  /** Whose passkeys are to go, because a device is lost. */
  let losing = $state<{ name: string; count: number }>();
  let lost = $state<HTMLDialogElement>();
  let leaving = $state<string>();
  let asking = $state<HTMLDialogElement>();
  async function people(change: Promise<General>, done: string) {
    busy = true;
    [personProblem, personNote] = ["", ""];
    try {
      const now = await change;
      // What is written in the other parts stays.
      general = general && { ...general, users: now.users };
      [person, password, personNote, sight] = ["", "", done, null];
      void onsaved();
    } catch (e) {
      personProblem = sentence(e);
    }
    busy = false;
  }
  const isKnown = $derived(Boolean(general?.users.some((u) => u.name === person.trim())));
  const keyed = $derived(Boolean(general?.users.find((u) => u.name === person.trim())?.passkeys));
  function setLogin(event: SubmitEvent) {
    event.preventDefault();
    const name = person.trim();
    if (!name) return void (personProblem = "Enter a name.");
    if (password.length < 8) return void (personProblem = "The password needs at least 8 characters.");
    const known = general?.users.some((u) => u.name === name);
    void people(setPerson(name, known ? { password } : !general?.users.length || role === "admin" ? { password, role: "admin" } : { password, role, cameras: sight }), known ? `${name} has a new password.` : `${name} can log in now.`);
  }

  /** The list under Accounts also shows what people change for themselves. */
  async function again() {
    const now = watches ? undefined : await getGeneral().catch(() => undefined);
    if (now && general) general = { ...general, users: now.users };
  }

  let theme = $state(getTheme());
  const NAMES = { system: "Auto", light: "Light", dark: "Dark" };
  const MOVING = { auto: "Auto", all: "All", still: "Still" };

  /** On a phone not all parts fit, and the open one may be out of sight. */
  function showOpen(nav: HTMLElement) {
    const link = nav.querySelector<HTMLElement>(`a[href="#settings/${open}"]`);
    if (!link) return;
    const [bar, own] = [nav.getBoundingClientRect(), link.getBoundingClientRect()];
    nav.scrollLeft += own.left + own.width / 2 - bar.left - bar.width / 2;
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("dialog, input, select")) && mayLeave("#home"))
      location.hash = "home";
  }}
/>

{#snippet amount(label: string, unit: string, field: "before" | "after" | "free" | "most" | "fps" | "threshold" | "size" | "known" | "copiesKeep" | "copiesSpeed", hint: string, placeholder = "")}
  {#if form}
    <label class="field">
      {label}
      <span class="unit"><input class="input" inputmode="decimal" {placeholder} bind:value={form[field]} /> {unit}</span>
      <span class="small mute">{hint}</span>
    </label>
  {/if}
{/snippet}

<Header title="Settings">
  {#snippet detail()}{open === "login" ? "For you" : watches ? "For this browser" : "For the whole system"}{/snippet}
</Header>

<nav class="parts" aria-label="Parts of the settings" {@attach showOpen}>
  {#each PARTS as [name, title] (name)}
    <a class={["button", open === name && "main"]} href="#settings/{name}" aria-current={open === name ? "page" : undefined}>{title}</a>
  {/each}
</nav>

{#if open === "browser"}
  <section class="card">
    <h2>Colours</h2>
    <div class="choice" role="group" aria-label="Colours">
      {#each THEMES as name (name)}
        <button
          type="button"
          aria-pressed={theme === name}
          onclick={() => {
            theme = name;
            setTheme(name);
          }}>{NAMES[name]}</button
        >
      {/each}
    </div>
  </section>
  <section class="card">
    <h2>Moving pictures</h2>
    <div class="choice" role="group" aria-label="Moving pictures">
      {#each PREVIEWS as name (name)}
        <button type="button" aria-pressed={previews.choice === name} onclick={() => choosePreviews(name)}>{MOVING[name]}</button>
      {/each}
    </div>
    <p class="small mute">
      Auto saves power: with more than 9 cameras, only those with motion or under the pointer move. The others are renewed
      every few seconds.
    </p>
  </section>
  <section class="card desk">
    <h2>Keyboard shortcuts</h2>
    <KeyList />
  </section>
{:else if open === "login"}
  {#if user}
    <Passkeys {app} {user} onchanged={again} />
  {:else}
    <section class="card">
      <h2>Your login</h2>
      <p class="mute">Nobody has to log in here. Add a person under <a class="link" href="#settings/people">Accounts</a> first.</p>
    </section>
  {/if}
{:else if !form || !general}
  <p class="mute empty">{problem || "Loading…"}</p>
{:else if open === "people"}
  <section class="card">
    <h2>Who can log in</h2>
    {#if general.users.length}
      <ul>
        {#each general.users as { name, role, cameras, code, passkeys } (name)}
          <li>
            <span>{name}</span>
            {#if role === "viewer"}
              <button
                class="button sees"
                type="button"
                title="Which cameras {name} may see"
                disabled={busy}
                onclick={() => {
                  limiting = { name, seen: cameras };
                  limits?.showModal();
                }}>{sightOf(cameras, overview.cameras)}</button
              >
            {/if}
            <button
              class="button"
              type="button"
              title={code ? `${name} needs a code from the phone to log in` : `Ask ${name} for a code from the phone as well`}
              disabled={busy}
              onclick={() => coding?.open(name, code)}>{code ? "Code is on" : "Add a code"}</button
            >
            {#if passkeys}
              <button
                class="button"
                type="button"
                title="Devices that log {name} in without the password"
                disabled={busy}
                onclick={() => {
                  losing = { name, count: passkeys };
                  lost?.showModal();
                }}>{passkeys === 1 ? "1 passkey" : `${passkeys} passkeys`}</button
              >
            {/if}
            <select
              class="button"
              aria-label="What {name} may do"
              disabled={busy}
              value={role}
              onchange={(e) => {
                const wanted = e.currentTarget.value as "admin" | "viewer";
                // Shows what counts until the server agrees.
                e.currentTarget.value = role;
                void people(setPerson(name, { role: wanted }), `${name} ${wanted === "admin" ? "may change everything" : "may only watch"} now.`);
              }}
            >
              <option value="admin">May change everything</option>
              <option value="viewer">May only watch</option>
            </select>
            <button
              class="button"
              type="button"
              disabled={busy}
              onclick={() => {
                leaving = name;
                asking?.showModal();
              }}>Remove</button
            >
          </li>
        {/each}
      </ul>
    {:else}
      <p class="mute">Nobody has to log in, so this page only opens on the computer it runs on.</p>
    {/if}
  </section>
  <form class="card" onsubmit={setLogin}>
    <h2>Add a person or change a password</h2>
    <div class="two">
      <label class="field">Name<input class="input" autocomplete="off" autocapitalize="off" maxlength="64" bind:value={person} /></label>
      <label class="field"
        >{isKnown ? "New password" : "Password"}<input
          class="input"
          type="password"
          autocomplete="new-password"
          bind:value={password}
        /></label
      >
    </div>
    {#if general.users.length && !isKnown}
      <div class="choice" role="group" aria-label="What this person may do">
        <button type="button" aria-pressed={role === "viewer"} onclick={() => (role = "viewer")}>May only watch</button>
        <button type="button" aria-pressed={role === "admin"} onclick={() => (role = "admin")}>May change everything</button>
      </div>
      {#if role === "viewer"}<CameraChoice cameras={overview.cameras} bind:seen={sight} />{/if}
    {/if}
    <p class="small mute">
      {isKnown
        ? `A new password logs this person out in all other browsers.${keyed ? " Passkeys stay. Remove them above if somebody else may have made one." : ""}`
        : general.users.length
          ? "Who may only watch cannot change, export or delete anything. Who sees only some cameras finds nothing of the others, also not in events and exports."
          : "The first person may change everything. From then on, everybody has to log in."}
    </p>
    {#if personProblem}<p class="red" role="alert">{personProblem}</p>{/if}
    {#if personNote}<p role="status">{personNote}</p>{/if}
    <div class="row end">
      <button class="button main" type="submit" disabled={busy || !person.trim() || !password}
        >{isKnown ? "Change password" : "Add person"}</button
      >
    </div>
  </form>
  <ProgramKeys {overview} />
{:else if open === "log"}
  <Log {overview} />
{:else if open === "installation"}
  <section class="card">
    <h2>Set on the server</h2>
    <dl class="fixed">
      <dt>Recordings</dt>
      <dd><code>{general.fixed.recordings}</code></dd>
      <dt>Databases and settings</dt>
      <dd><code>{general.fixed.data}</code></dd>
      <dt>Exports</dt>
      <dd>{#if general.fixed.exports}<code>{general.fixed.exports}</code>{:else}Not set, so nothing can be kept on the server{/if}</dd>
      <dt>Address of this page</dt>
      <dd><code>{general.fixed.listen}</code>{general.fixed.https ? ", over HTTPS" : ""}</dd>
    </dl>
    <p class="small mute">
      Paths inside the container. They are set in <code>nvr.toml</code> and count after a restart. What you change on these pages
      is stored among the data and counts at once.
    </p>
  </section>
{:else}
  {#if open === "notifications"}
    <Messages
      {overview}
      {general}
      bind:unsaved
      onchanged={(now) => {
        // What is written about MQTT stays.
        if (general) general = { ...general, messages: now.messages, notices: now.notices };
      }}
    />
    <HomeAway bind:unsaved={planning} />
  {/if}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void save();
    }}
  >
    {#if open === "recordings"}
      <section class="card">
        <h2>How long recordings stay</h2>
        <div class="field">
          All recordings
          <Days label="All recordings" bind:value={form.keep} first="14" />
        </div>
        <div class="field">
          With events
          <Days label="With events" bind:value={form.events} autoLabel="Same" first="30" />
        </div>
        <div class="field">
          With motion
          <Days label="With motion" bind:value={form.motion} autoLabel="Same" first="14" />
        </div>
        <p class="meaning">{meaning(form)}</p>
        {#if lasts !== undefined}
          <p class="small mute">
            {lasts === Infinity
              ? "At the present pace there is room for all of it."
              : `At the present pace the disk holds about ${many(lasts)} of everything.`}
            {#if storage}{size(overview.recorder.free_bytes ?? 0)} are free.{/if}
            {#if own}{own === 1 ? "One camera has" : `${own} cameras have`} a setting of {own === 1 ? "its" : "their"} own.{/if}
          </p>
        {/if}
        {#if !general.detects && (form.events || form.motion)}
          <p class="small red">Nothing is detected on any camera, so no recording is known to have an event or motion.</p>
        {/if}
      </section>
      <section class="card">
        <h2>Around an event</h2>
        <div class="two">
          {@render amount("Before it", "seconds", "before", "What is kept along with an event or motion.")}
          {@render amount("After it", "seconds", "after", "Recordings consist of files of some seconds, so a little more stays.")}
        </div>
      </section>
      <section class="card">
        <h2>Disk</h2>
        <div class="two">
          {@render amount("Always leave free", "GB", "free", "Below this, the least important recordings are deleted.")}
          {@render amount("Recordings may take", "GB", "most", "Useful if the disk is shared with something else.", "All")}
        </div>
      </section>
      <section class="card">
        <div class="title">
          <div>
            <h2>Settings beside the recordings</h2>
            <p class="small mute">
              Keeps a copy of cameras, zones, names, accounts and events on the disk with the recordings, once a day and soon after a change. If the disk of
              the system breaks, install this program on a new one: it finds the copy and offers it. Passwords of cameras are in it, too.
            </p>
          </div>
          <Switch on={form.backup} label="Settings beside the recordings" onchange={(on) => form && (form.backup = on)} />
        </div>
        {#if form.backup && general.backup}
          <p class={["small", general.backup.error ? "red" : "mute"]}>{backedUp(general.backup, Date.now())}</p>
        {/if}
      </section>
      <section class="card">
        <div class="title">
          <div>
            <h2>Copies in another place</h2>
            <p class="small mute">
              If somebody takes this server away or its disk breaks, recordings with events and bookmarks are still there. Each is copied some
              seconds after it was made.
            </p>
          </div>
          <Switch on={form.copies} label="Copies in another place" onchange={(on) => form && (form.copies = on)} />
        </div>
        {#if form.copies}
          <label class="field"
            >Address<input
              class="input"
              autocapitalize="off"
              autocomplete="off"
              spellcheck="false"
              placeholder="https://nas.example/dav/cameras"
              bind:value={form.copiesUrl}
            />
            <span class="small mute">A folder that can be reached by WebDAV, for example of Nextcloud or a NAS. Use https:// outside of your own network.</span>
          </label>
          <div class="two">
            <label class="field"
              >Name<input class="input" autocapitalize="off" autocomplete="off" spellcheck="false" bind:value={form.copiesUser} /></label
            >
            <label class="field"
              >Password<input
                class="input"
                type="password"
                autocomplete="off"
                placeholder={general.values.copies?.password ? "Stays as it is" : ""}
                bind:value={form.copiesPassword}
              /></label
            >
            {@render amount("Copies stay for", "days", "copiesKeep", "Older ones are deleted there. If the place is full, the oldest go first.")}
            {@render amount("No faster than", "Mbit/s", "copiesSpeed", "Leaves room for others on your line to the internet.")}
          </div>
          {#if !general.detects}
            <p class="small red">Nothing is detected on any camera, so only bookmarks are copied.</p>
          {/if}
          {#if general.copies}
            <p class={["small", general.copies.error ? "red" : "mute"]}>{copied(general.copies, Date.now())}</p>
          {/if}
        {/if}
      </section>
    {:else if open === "detection"}
      <section class="card">
        <div class="title">
          <div>
            <h2>Look for people and things</h2>
            <p class="small mute">A camera can have its own choice in <a class="link" href="#setup">Camera setup</a>.</p>
          </div>
          <Switch on={form.detect} label="Detection" onchange={(on) => form && (form.detect = on)} />
        </div>
        {#if form.detect}
          <div class="table">
            {#each Object.entries(OBJECTS) as [name, [, many]] (name)}
              {const object = $derived(name as ObjectName)}
              {const on = $derived(form.objects.includes(object))}
              <div class="object">
                <button class={["button", on && "main"]} type="button" aria-pressed={on} onclick={() => look(object)}>{many}</button>
                <select
                  class="button"
                  aria-label="How sure it has to be: {many}"
                  disabled={!on}
                  value={form.sures[object] ?? ""}
                  onchange={(e) => form && (form.sures = { ...form.sures, [object]: e.currentTarget.value })}
                >
                  <option value="">As below</option>
                  {#each sures(form.sures[object]) as s (s)}<option value={s}>{s} % sure</option>{/each}
                </select>
              </div>
            {/each}
          </div>
          {#if missesTrucks(form.objects)}<p class="small mute">Vans and pickups are often taken for trucks. Choose trucks as well to miss none.</p>{/if}
          <label class="field narrow"
            >How sure it has to be
            <select class="button" bind:value={form.sure}>
              <option value="">As suits the model</option>
              {#each sures(form.sure) as s (s)}<option value={s}>{s} %</option>{/each}
            </select>
            <span class="small mute">More means fewer mistakes, but also less that is found.</span>
          </label>
        {/if}
      </section>
      {#if form.detect}
        <section class="card">
          <h2>Finer settings</h2>
          <div class="two">
            {@render amount("Pictures per second", "", "fps", "For each camera. More follows fast movement better and needs more power.")}
            {@render amount("Change that counts as motion", "of 255", "threshold", "In brightness. Less notices more, also rain and shadows.")}
            {@render amount("Smallest object", "% of the picture", "size", "Its longer side. Leaves out what is far away. 0 for no limit.")}
          </div>
        </section>
      {/if}
      <section class="card">
        <div class="title">
          <div>
            <h2>Faces</h2>
            <p class="small mute">Says who it was, for people you name on the page People. A face has to be about 30 pixels high in the recording. Nothing leaves this server.</p>
          </div>
          <Switch on={form.faces} label="Faces" onchange={(on) => form && (form.faces = on)} />
        </div>
        <div class="title">
          <div>
            <h2>Cats and dogs</h2>
            <p class="small mute">Says which one it was, for those you name on the page Pets. Similar cats can be mixed up. Nothing leaves this server.</p>
          </div>
          <Switch on={form.pets} label="Cats and dogs" onchange={(on) => form && (form.pets = on)} />
        </div>
        <div class="title">
          <div>
            <h2>Number plates</h2>
            <p class="small mute">Reads the plates of cars, trucks, buses and motorcycles, so that events can be found by them.</p>
          </div>
          <Switch on={form.plates} label="Number plates" onchange={(on) => form && (form.plates = on)} />
        </div>
      </section>
      <section class="card">
        <h2>List of events</h2>
        {@render amount("Events stay in the list for", "days", "known", "With their picture and description, even when the recording is gone. At least as long as recordings with events.")}
      </section>
    {:else if open === "notifications"}
      <section class="card">
        <div class="title">
          <div>
            <h2>If this server is gone</h2>
            <p class="small mute">
              Without power or internet it cannot tell you anything. So it gives a sign of life every minute while recording works, and a service
              elsewhere tells you when that stops.
            </p>
          </div>
          <Switch on={form.alive} label="Sign of life" onchange={(on) => form && (form.alive = on)} />
        </div>
        {#if form.alive}
          {const known = $derived(general.values.alive?.host)}
          <label class="field"
            >Address<input
              class="input"
              autocapitalize="off"
              autocomplete="off"
              spellcheck="false"
              placeholder={known ? `Stays as it is (${known})` : "https://hc-ping.com/…"}
              bind:value={form.aliveUrl}
            />
            <span class="small mute">From a service such as healthchecks.io, or Uptime Kuma on another computer. Let it wait for about five minutes.</span>
          </label>
          {#if known && (general.values.alive?.enabled ?? true)}
            {const sign = $derived(general.notices.alive)}
            <p class={["small", sign.error ? "red" : "mute"]}>
              {sign.error ? `No sign of life: ${sign.error}.` : sign.time_ms ? `Last sign of life at ${clock(sign.time_ms)}.` : "The first sign of life follows in a few seconds."}
            </p>
          {/if}
        {/if}
      </section>
      <section class="card">
        <div class="title">
          <div>
            <h2>MQTT</h2>
            <p class="small mute">For Home Assistant and other programs: who is where right now, every event with a picture, and whether each camera is recorded.</p>
          </div>
          <Switch on={form.mqtt} label="MQTT" onchange={(on) => form && (form.mqtt = on)} />
        </div>
        {#if form.mqtt}
          <div class="two">
            <label class="field"
              >Broker<input class="input" autocapitalize="off" spellcheck="false" placeholder={form.mqttEncrypted ? "broker.home:8883" : "192.168.1.5:1883"} bind:value={form.broker} /></label
            >
            <label class="field"
              >Topics begin with<input class="input" autocapitalize="off" spellcheck="false" bind:value={form.topic} /></label
            >
            <label class="field"
              >Name<input class="input" autocapitalize="off" autocomplete="off" spellcheck="false" bind:value={form.mqttUser} /></label
            >
            <label class="field"
              >Password<input
                class="input"
                type="password"
                autocomplete="off"
                placeholder={general.values.mqtt?.password ? "Stays as it is" : ""}
                bind:value={form.mqttPassword}
              /></label
            >
          </div>
          <div class="title">
            <div class="field">
              Encrypted
              <span class="small mute">Nobody in the network can read along. The broker has to offer it, usually at port 8883.</span>
            </div>
            <Switch on={form.mqttEncrypted} label="Encrypted" onchange={(on) => form && (form.mqttEncrypted = on)} />
          </div>
          {#if form.mqttEncrypted}
            <label class="field wide"
              >Certificate of the broker<textarea
                class="input"
                rows="4"
                autocapitalize="off"
                autocomplete="off"
                spellcheck="false"
                placeholder="-----BEGIN CERTIFICATE-----"
                bind:value={form.mqttCertificate}
              ></textarea>
              <span class="small mute">Needed if somebody made it at home. Then only this broker is trusted. Never enter the private key.</span></label
            >
          {/if}
          <div class="title">
            <div class="field">
              Home Assistant finds the cameras by itself
              <span class="small mute">Each camera becomes a device with sensors and the picture of the last event.</span>
            </div>
            <Switch on={form.discovery} label="Home Assistant finds the cameras by itself" onchange={(on) => form && (form.discovery = on)} />
          </div>
          {#if general.notices.mqtt}
            <p class={["small", general.notices.mqtt.connected ? "mute" : "red"]}>
              {general.notices.mqtt.connected ? "Connected." : `Not connected: ${general.notices.mqtt.error}.`}
            </p>
          {/if}
        {/if}
      </section>
    {:else}
      <section class="card">
        <div class="title">
          <div>
            <h2>Search by words</h2>
            <p class="small mute">Finds events by what they look like, such as “red jacket”. In English, and nothing leaves this server.</p>
          </div>
          <Switch on={form.search} label="Search by words" onchange={(on) => form && (form.search = on)} />
        </div>
      </section>
      <section class="card">
        <div class="title">
          <div>
            <h2>Descriptions</h2>
            <p class="small mute">A language model says what happened, and corrects a cat that was taken for a person.</p>
          </div>
          <Switch on={form.describe} label="Descriptions" onchange={(on) => form && (form.describe = on)} />
        </div>
        {#if form.describe}
          <div class="two">
            <label class="field"
              >Address of the server<input
                class="input"
                autocapitalize="off"
                spellcheck="false"
                placeholder="http://127.0.0.1:8081"
                bind:value={form.server}
              /><span class="small mute">llama.cpp, Ollama, vLLM or another one with the protocol of OpenAI. Pictures of events are sent there.</span></label
            >
            <label class="field"
              >Model<input class="input" autocapitalize="off" spellcheck="false" placeholder="The only one" bind:value={form.model} /><span
                class="small mute">Only needed if the server has several.</span
              ></label
            >
          </div>
        {/if}
      </section>
    {/if}

    {#if problem || changed || saved}
      <div class="card save">
        <p class={["small", problem ? "red" : "mute"]} role={problem ? "alert" : "status"}>
          {problem || (changed ? (restarts ? "Saving starts detection again, which takes a moment. Recording goes on." : "Recording goes on while this changes.") : "Saved.")}
        </p>
        {#if changed}
          <button class="button" type="button" disabled={busy} onclick={undo}>Undo</button>
          <button class="button main" type="submit" disabled={busy}>{busy ? "Saving…" : "Save"}</button>
        {/if}
      </div>
    {/if}
  </form>
{/if}

<CodeBox
  bind:this={coding}
  onchanged={(now, done) => {
    if (general) general = { ...general, users: now.users };
    [personProblem, personNote] = ["", done];
  }}
/>

<dialog bind:this={lost} class="card" aria-labelledby="losing">
  <h2 id="losing">Remove the passkeys of {losing?.name}?</h2>
  <p class="mute">
    Do this if a device is lost. {losing?.name} is logged out where a passkey was used, and logs in with the password again. Who still has the
    device can add new ones under Your login.
  </p>
  <div class="row end">
    <button class="button" type="button" onclick={() => lost?.close()}>Keep</button>
    <button
      class="button main"
      type="button"
      disabled={busy}
      onclick={() => {
        lost?.close();
        if (losing) void people(removePasskeys(losing.name), `${losing.name} has no passkeys any more.`);
      }}>Remove</button
    >
  </div>
</dialog>

<dialog bind:this={asking} class="card" aria-labelledby="leaving">
  <h2 id="leaving">Remove {leaving}?</h2>
  <p class="mute">{leaving} is logged out everywhere and cannot log in any more.</p>
  <div class="row end">
    <button class="button" type="button" onclick={() => asking?.close()}>Keep</button>
    <button
      class="button main"
      type="button"
      onclick={() => {
        asking?.close();
        if (leaving) void people(removePerson(leaving), `${leaving} was removed.`);
      }}>Remove</button
    >
  </div>
</dialog>

<dialog class="card" aria-label="Which cameras" bind:this={limits} onclose={() => (limiting = undefined)}>
  {#if limiting}
    <h2>What {limiting.name} may see</h2>
    <div class="sight"><CameraChoice cameras={overview.cameras} bind:seen={limiting.seen} /></div>
    <p class="small mute">
      {limiting.seen ? "Nothing of the other cameras can be found, and those you add later stay hidden, too." : "Cameras you add later can be seen as well."}
    </p>
    <div class="row end">
      <button class="button" type="button" onclick={() => limits?.close()}>Cancel</button>
      <button
        class="button main"
        type="button"
        onclick={() => {
          if (limiting) {
            const { name, seen } = limiting;
            void people(setPerson(name, { cameras: seen }), `What ${name} may see was changed.`);
          }
          limits?.close();
        }}>Save</button
      >
    </div>
  {/if}
</dialog>

<style>
  .sight {
    display: grid;
    justify-items: start;
    gap: 12px;
    margin-top: 16px;
  }
  .parts {
    display: flex;
    gap: 8px;
    overflow-x: auto;
    /* The outline of a chosen link would be cut off. */
    margin: -4px;
    padding: 4px;
  }
  .parts a {
    flex: none;
  }
  form:not(.card) {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  form,
  section {
    max-width: 860px;
  }
  section,
  form.card {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 18px;
    padding: 20px 24px 24px;
  }
  .title,
  .two,
  .table,
  ul,
  form.card .row {
    width: 100%;
  }
  .title {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }
  .two {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px 24px;
  }
  .field {
    display: grid;
    align-content: start;
    gap: 6px;
    font-weight: 500;
  }
  .field .small,
  .unit {
    font-weight: 400;
  }
  .unit {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .unit .input {
    width: 110px;
  }
  .narrow {
    max-width: 340px;
  }
  .meaning {
    padding: 14px 16px;
    border-radius: 12px;
    background: var(--fill);
  }
  .table {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
    gap: 10px 24px;
  }
  .object {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }
  select.button {
    justify-items: start;
    text-align: left;
  }
  select:disabled {
    opacity: 0.4;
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
    gap: 8px;
    min-height: 60px;
    border-bottom: 1px solid var(--line);
    font-weight: 500;
    overflow-wrap: anywhere;
  }
  li:last-child {
    border-bottom: 0;
  }
  li span {
    flex: 1;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 10px 24px;
    margin: 0;
  }
  dt {
    font-weight: 500;
  }
  dd {
    margin: 0;
    color: var(--mute);
    overflow-wrap: anywhere;
  }
  .save {
    position: sticky;
    bottom: calc(var(--tabs) + 16px);
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 12px 12px 12px 20px;
    box-shadow: var(--shadow);
  }
  .save p {
    flex: 1;
  }
  .row {
    display: flex;
    gap: 8px;
  }
  .end {
    justify-content: flex-end;
  }
  .link {
    text-decoration: underline;
    text-underline-offset: 3px;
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
  dialog p {
    margin: 12px 0 20px;
  }
  @media (max-width: 760px) {
    section,
    form.card {
      padding: 16px;
    }
    .two {
      grid-template-columns: minmax(0, 1fr);
    }
    .fixed {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }
    .fixed dd {
      margin-bottom: 10px;
    }
    .desk {
      display: none;
    }
    li {
      flex-wrap: wrap;
      justify-content: flex-start;
      padding: 12px 0;
    }
    li span {
      flex-basis: 100%;
    }
    .sees {
      order: 1;
    }
  }
  textarea.input {
    height: 104px;
    padding: 12px 14px;
    font: 13px/20px ui-monospace, monospace;
    resize: vertical;
  }
  .wide {
    width: 100%;
  }
</style>
