<script lang="ts">
  /** What switches between home and away: a hand, the phones in the network, or a plan of the week. */
  import { switchExample } from "./bookmarks.ts";
  import { copyText } from "./copy.ts";
  import { type By, BY, DAY_NAMES, FIRST_SPAN, type HomeState, isAddress, type Span, wrongInWeek } from "./home.ts";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import { addPhone, changeHome, getHome, removePhone, sentence } from "./setup.ts";
  import { moment } from "./time.ts";

  let { unsaved = $bindable() }: { unsaved: boolean } = $props();

  let home = $state.raw<HomeState>();
  let week = $state<Span[]>([]);
  let name = $state("");
  let address = $state("");
  /** Another device than this one is being added. */
  let other = $state(false);
  let busy = $state(false);
  let problem = $state("");

  const changed = $derived(home?.by === "week" && JSON.stringify(week) !== JSON.stringify(home.week.length ? home.week : [FIRST_SPAN]));
  const planned = $derived(home?.by !== "week" || home.week.length > 0);
  $effect(() => {
    unsaved = changed && !busy;
    return () => void (unsaved = false);
  });

  const copy = (list: Span[]): Span[] => (list.length ? list : [FIRST_SPAN]).map((s) => ({ ...s, days: [...s.days] }));
  async function run(work: Promise<HomeState>, after?: () => void) {
    if (busy) return;
    [busy, problem] = [true, ""];
    try {
      home = await work;
      week = copy(home.week);
      after?.();
    } catch (e) {
      problem = sentence(e);
    }
    busy = false;
  }
  void run(getHome());
  // Whether somebody has come is seen without loading the page again.
  $effect(() => {
    if (home?.by !== "phones") return;
    const every = setInterval(() => !busy && !document.hidden && getHome().then((now) => (home = now), () => {}), 15_000);
    return () => clearInterval(every);
  });

  function save() {
    problem = wrongInWeek(week) ?? "";
    if (!problem) void run(changeHome({ week, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone }));
  }
  function add(e: SubmitEvent) {
    e.preventDefault();
    if (!name.trim()) return void (problem = "Give it a name, such as Anna.");
    if (other && !isAddress(address)) return void (problem = "Enter the IP address of the phone: four numbers with dots, such as 192.168.1.20.");
    void run(addPhone({ name: name.trim(), ...(other ? { address: address.trim() } : {}) }), () => {
      [name, address, other] = ["", "", false];
    });
  }
  /** The key itself is shown only once, where it is made. */
  const command = switchExample(location.origin, "YOUR_KEY");
  let copied = $state("");
  const copyIt = async () => (copied = (await copyText(command)) ? "Copied." : "This browser does not allow copying here. Select the text instead.");
  const mine = $derived(home?.phones.some((p) => p.mine) ?? false);
</script>

<section class="card" aria-labelledby="home-away">
  <h2 id="home-away">Home and away</h2>
  {#if home}
    <div class="choice" role="group" aria-label="What switches it">
      {#each BY as [by, title] (by)}
        <button type="button" disabled={busy} aria-pressed={home.by === by} onclick={() => home?.by !== by && run(changeHome({ by: by as By }))}>{title}</button>
      {/each}
    </div>
    <p class="small mute">
      {#if home.by === "hand"}
        You switch it at the bottom of the menu. Messages can be for one of both, for example only while nobody is at home.
      {:else if home.by === "phones"}
        Away begins when no phone has been in the Wi-Fi for ten minutes, and home when the first one is back. Nothing has to be
        installed, and nothing but that is looked at. If you switch by hand, that holds until somebody comes or the last one leaves.
      {:else}
        Away at these times. If you switch by hand, that holds until the next of them begins or ends.
      {/if}
    </p>

    {#if home.by === "phones"}
      {#if home.phones.length}
        <ul>
          {#each home.phones as p (p.name)}
            <li>
              <span class="about">
                <b>{p.name}</b>{#if p.mine}<span class="small mute">This device</span>{/if}
              </span>
              <span class={["small", !p.home && "mute"]}>{p.home ? "At home" : `Away since ${moment(p.seen_ms, time.now)}`}</span>
              <button class="button icon" type="button" disabled={busy} aria-label="Remove {p.name}" title="Remove" onclick={() => run(removePhone(p.name))}
                ><Icon name="close" size={16} /></button
              >
            </li>
          {/each}
        </ul>
      {/if}
      {#if home.phones.some((p) => !p.home)}
        <p class="small mute">Somebody is at home but shown as away? The phone may have got another address. Open this page on it once.</p>
      {/if}
      {#if (home.here && !mine) || other}
        <form class="row" onsubmit={add}>
          <label><span class="small mute">Whose phone it is</span><input class="input" maxlength="40" placeholder="Anna" bind:value={name} /></label>
          {#if other}
            <label
              ><span class="small mute">IP address of the phone</span><input class="input" inputmode="decimal" placeholder="192.168.1.20" bind:value={address} /></label
            >
          {/if}
          <button class="button main" type="submit" disabled={busy}>{busy ? "Looking…" : other ? "Add" : "Add this device"}</button>
        </form>
        {#if other}
          <div class="small mute where">
            <p>The phone has to be in the Wi-Fi at home, with its screen on. Its IP address is here:</p>
            <ul class="plain">
              <li><b>iPhone:</b> Settings, Wi-Fi, the <i>i</i> next to your network, <i>IP Address</i>.</li>
              <li><b>Android:</b> Settings, Wi-Fi, your network, <i>IP address</i>. Some phones hide it under <i>Advanced</i> or <i>View more</i>.</li>
            </ul>
            <p>It is easier to open this page on the phone itself: then you enter only the name.</p>
          </div>
        {:else}
          <p class="small mute">The name is only for you, to see who is at home. The address of this device is found by itself.</p>
        {/if}
      {:else if !mine}
        <p>Open this page on each phone that belongs to your home, while it is in the Wi-Fi there. Enter whose it is and press <i>Add this device</i>.</p>
      {:else if home.phones.length === 1}
        <p class="small mute">Add the others as well: open this page on each phone that belongs to your home.</p>
      {/if}
      <button class="link small" type="button" onclick={() => ([other, problem] = [!other, ""])}>{other ? "Cancel" : "Add another phone by its IP address"}</button>
    {:else if home.by === "week"}
      {#each week as span, i (i)}
        <div class="row span" role="group" aria-label="Time {i + 1}">
          <div class="days">
            {#each DAY_NAMES as day, d (day)}
              {const on = $derived(span.days.includes(d))}
              <button
                class={["button", on && "main"]}
                type="button"
                aria-pressed={on}
                onclick={() => (span.days = on ? span.days.filter((x) => x !== d) : [...span.days, d].sort())}>{day}</button
              >
            {/each}
          </div>
          <span class="hours">
            <input class="input" type="time" aria-label="From" bind:value={span.from} /> to
            <input class="input" type="time" aria-label="To" bind:value={span.to} />
          </span>
          {#if week.length > 1}
            <button class="button icon" type="button" aria-label="Remove this time" title="Remove" onclick={() => (week = week.filter((_, n) => n !== i))}
              ><Icon name="close" size={16} /></button
            >
          {/if}
        </div>
      {/each}
      <div class="row">
        <button class="button" type="button" onclick={() => (week = [...week, { days: [5, 6], from: "10:00", to: "12:00" }])}>Add a time</button>
        {#if changed || !planned}<button class="button main" type="button" disabled={busy} onclick={save}>{busy ? "Saving…" : "Save the plan"}</button>{/if}
      </div>
    {/if}
  {/if}
  {#if problem}<p class="red" role="alert">{problem}</p>{/if}
  <div class="api">
    <h3>From another program, by the API</h3>
    <p class="small mute">
      An alarm, a smart lock or Home Assistant can switch it as well.
      <a href="#settings/people">Make a key under Accounts</a> with <i>Switch between home and away</i> on, and put it in here:
    </p>
    <pre>{command}</pre>
    <p class="small mute">
      <code>true</code> is away and <code>false</code> is at home. It counts like the button in the menu{home && home.by !== "hand" ? ", and the last one that switches wins" : ""}.
    </p>
    <div class="row">
      <button class="button" type="button" onclick={copyIt}>Copy command</button>
      {#if copied}<span class="small" role="status">{copied}</span>{/if}
    </div>
  </div>
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 16px;
    max-width: 860px;
    padding: 20px 24px 24px;
  }
  p {
    margin: 0;
  }
  ul {
    width: 100%;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }
  .api {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    justify-items: start;
    gap: 10px;
    width: 100%;
    padding-top: 16px;
    border-top: 1px solid var(--line);
  }
  h3 {
    margin: 0;
    font-size: 15px;
    font-weight: 500;
  }
  pre {
    max-width: 100%;
    margin: 0;
    overflow-x: auto;
    font-family: ui-monospace, monospace;
    font-size: 13px;
    line-height: 20px;
    user-select: all;
    -webkit-user-select: all;
  }
  a {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .about {
    display: grid;
    flex: 1;
    min-width: 0;
  }
  b {
    overflow: hidden;
    font-weight: 500;
    text-overflow: ellipsis;
  }
  .row,
  .days,
  .hours {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .days .button {
    min-width: 52px;
    padding: 0 8px;
  }
  .row label {
    display: grid;
    gap: 4px;
  }
  .row label .input {
    width: 200px;
  }
  form.row {
    align-items: end;
  }
  .where {
    display: grid;
    gap: 8px;
  }
  .plain li {
    display: list-item;
    padding: 2px 0;
    border: 0;
  }
  .hours .input {
    width: 124px;
  }
  .span {
    gap: 10px 20px;
  }
  @media (max-width: 760px) {
    section {
      padding: 16px;
    }
    .row label,
    .row label .input {
      width: 100%;
    }
    .days {
      display: grid;
      grid-template-columns: repeat(7, 1fr);
      gap: 4px;
      width: 100%;
    }
    .days .button {
      min-width: 0;
      padding: 0;
      font-size: 13px;
    }
  }
</style>
