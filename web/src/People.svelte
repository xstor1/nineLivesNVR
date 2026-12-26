<script lang="ts">
  /** Whose faces and number plates these are, and which cats and dogs. */
  import { type Found, type Overview } from "./api.ts";
  import Cat from "./Cat.svelte";
  import { LEAD } from "./events.ts";
  import Header from "./Header.svelte";
  import Icon from "./Icon.svelte";
  import { time } from "./now.svelte.ts";
  import {
    addFace,
    addPerson,
    addPicture,
    called,
    faceUrl,
    forgetPlate,
    getKnown,
    isPet,
    latest,
    type Known,
    nameless,
    namePlate,
    type Person,
    pictureUrl,
    refuseFace,
    plainPlate,
    platesOf,
    plateUrl,
    reason,
    removePerson,
    removePicture,
    renamePerson,
    smaller,
    strangers,
    titleOf,
    withPlates,
  } from "./people.ts";
  import { moment } from "./time.ts";

  let { overview, watches, limited }: { overview: Overview; watches: boolean; limited: boolean } = $props();

  const FACES = 60;
  const LATELY = 8;
  const PLATES = 200;

  const faces = $derived(overview.analyzer?.faces ?? false);
  const pets = $derived(overview.analyzer?.pets ?? false);
  const plates = $derived(overview.analyzer?.plates ?? false);

  let known = $state.raw<Known>();
  let strange = $state.raw<Found[]>([]);
  let named = $state.raw<ReadonlySet<number>>(new Set());
  let animals = $state.raw<Found[]>([]);
  let seen = $state.raw<Found[]>([]);
  let failed = $state(false);

  async function load() {
    try {
      [known, strange, animals, seen] = await Promise.all([
        getKnown(),
        faces ? strangers(FACES) : [],
        pets ? strangers(FACES, true) : [],
        plates ? withPlates(PLATES) : [],
      ]);
      failed = false;
    } catch {
      failed = true;
    }
  }
  $effect(() => {
    void load();
    const timer = setInterval(() => !document.hidden && load(), 10_000);
    return () => clearInterval(timer);
  });

  const cars = $derived(platesOf(seen));
  /** Known plates that were not seen lately. */
  const away = $derived(
    (known?.plates ?? []).filter((p) => !cars.some((c) => plainPlate(c.text) === plainPlate(p.text))),
  );
  const camera = (name: string) => overview.cameras.find((c) => c.name === name)?.title ?? name;
  const link = (e: Found) => `#camera/${e.camera}/${Math.max(e.start_ms - LEAD, 0)}?event=${e.id}`;

  let problem = $state("");
  let busy = $state(false);
  async function act(work: () => Promise<unknown>, dialog?: HTMLDialogElement) {
    if (busy) return;
    busy = true;
    problem = "";
    try {
      await work();
      await load();
      dialog?.close();
    } catch (e) {
      problem = reason(e);
    }
    busy = false;
  }

  /** The face, the animal or the plate that gets a name. */
  let naming = $state<HTMLDialogElement>();
  let face = $state.raw<Found>();
  let plate = $state("");
  let shown = $state.raw<Found>();
  let name = $state("");
  /** Those that it can be. */
  const others = $derived(known?.people.filter((p) => p.pet === (face !== undefined && isPet(face))) ?? []);
  function nameFace(e: Found) {
    [face, shown, plate, name, problem] = [e, e, "", "", ""];
    naming?.showModal();
  }
  function nameCar(text: string, now: string | null, e?: Found) {
    [face, shown, plate, name, problem] = [undefined, e, text, now ?? "", ""];
    naming?.showModal();
  }
  const give = (person?: Person) =>
    act(async () => {
      if (plate) return namePlate(plate, name);
      if (!face) return;
      const id = person?.id ?? called(others, name)?.id ?? (await addPerson(name, isPet(face)));
      await addFace(id, face.id);
      named = new Set([...named, face.id]);
    }, naming);

  const refuse = (e: Found, dialog?: HTMLDialogElement) =>
    act(async () => {
      await refuseFace(e.id);
      named = new Set([...named, e.id]);
    }, dialog);

  /** The person whose pictures are open. */
  let editing = $state<HTMLDialogElement>();
  let chosen = $state<number>();
  /** Faces may have no name again. */
  const forget = (work: Promise<unknown>) => work.then(() => (named = new Set()));
  let removing = $state(false);
  const person = $derived(known?.people.find((p) => p.id === chosen));
  /** Where the name was given lately. It may be wrong. */
  let lately = $state.raw<Found[]>([]);
  function edit(p: Person) {
    [chosen, name, problem, removing, lately] = [p.id, p.name, "", false, []];
    editing?.showModal();
    latest(p.id, LATELY).then((l) => p.id === chosen && (lately = l), () => {});
  }
  let adding = $state<HTMLDialogElement>();
  function add() {
    [name, problem] = ["", ""];
    adding?.showModal();
  }
  const upload = (field: HTMLInputElement) =>
    act(async () => {
      const files = [...(field.files ?? [])];
      field.value = "";
      for (const file of files) if (chosen !== undefined) await addPicture(chosen, await smaller(file));
    });
</script>

{#snippet knownOnes(title: string, list: Person[])}
  {#if list.length}
    <section>
      <h2>{title}</h2>
      <ul>
        {#each list as p (p.id)}
          <li class="card">
            {const usable = $derived(p.pictures.filter((n) => !known?.faceless.includes(n)))}
            <span class="faces">
              {#each p.pictures.slice(0, 4) as n (n)}<img src={pictureUrl(n)} alt="" loading="lazy" />{/each}
              {#if !p.pictures.length}<span class="blank"><Cat size={36} asleep /></span>{/if}
            </span>
            <div class="text">
              <b>{p.name}</b>
              <!-- Who sees only some cameras gets no pictures, they may come from the others. -->
              {#if !limited}
                <span class={["small", usable.length ? "mute" : "red"]}
                  >{usable.length ? `${usable.length} ${usable.length === 1 ? "picture" : "pictures"}` : p.pet ? "Needs a picture" : "Needs a picture with a face"}</span
                >
              {/if}
            </div>
            <div class="row">
              <a class="button" href="#events?person={p.id}">Events</a>
              {#if !watches}<button class="button" type="button" onclick={() => edit(p)}>Edit</button>{/if}
            </div>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
{/snippet}

{#snippet withoutName(unknown: Found[], pet: boolean)}
  <section>
    <h2>{pet ? "Cats and dogs without a name" : "Faces without a name"}</h2>
    {#if unknown.length}
      <p class="small mute">
        {watches
          ? "The newest first."
          : pet
            ? "Press one to say which it is. Delete it if you do not know it: it does not ask again."
            : "Press a face to say who it is. Delete it if it is blurred or on a television: it does not ask again."}
      </p>
      {#if problem && !naming?.open}<p class="small red" role="alert">{problem}</p>{/if}
      <div class="strangers">
        {#each unknown as e (e.id)}
          <div class="stranger">
            <svelte:element
              this={watches ? "a" : "button"}
              class="card face"
              href={watches ? link(e) : undefined}
              type={watches ? undefined : "button"}
              role={watches ? "link" : "button"}
              onclick={watches ? undefined : () => nameFace(e)}
            >
              <img src={faceUrl(e.id)} alt={pet ? "Pet" : "Face"} loading="lazy" />
              <span class="small">{camera(e.camera)}</span>
              <span class="small mute digits">{moment(e.start_ms, time.now)}</span>
            </svelte:element>
            {#if !watches}
              <button class="cross" type="button" aria-label={pet ? "Delete this picture" : "Delete this face"} title={pet ? "Delete this picture" : "Delete this face"} disabled={busy} onclick={() => refuse(e)}
                ><Icon name="close" size={16} /></button
              >
            {/if}
          </div>
        {/each}
      </div>
    {:else}
      <p class="mute">None right now. {pet ? "Cats and dogs" : "Faces"} show up here when a camera sees them clearly.</p>
    {/if}
  </section>
{/snippet}

<Header title={titleOf({ faces, pets, plates })}>
  {#snippet detail()}Names are given here and stay on this server{/snippet}
  {#snippet actions()}
    {#if faces && !watches}<button class="button" type="button" onclick={add}>Add a person</button>{/if}
  {/snippet}
</Header>

{#if known?.error}<p class="card trouble">Nothing can be recognised right now: {known.error}</p>{/if}

{#if !faces && !pets && !plates}
  <div class="mute empty">
    <p>Neither faces, pets nor number plates are looked for.</p>
    {#if !watches}<p><a class="link" href="#settings/detection">Switch them on in the settings</a></p>{/if}
  </div>
{:else if !known}
  <p class="mute empty">{failed ? "This cannot be read right now. Trying again." : "Loading…"}</p>
{:else}
  {#if faces}
    {@render knownOnes("Known people", known.people.filter((p) => !p.pet))}
    {@render withoutName(nameless(strange, named), false)}
  {/if}
  {#if pets}
    {@render knownOnes("Known cats and dogs", known.people.filter((p) => p.pet))}
    {@render withoutName(nameless(animals, named), true)}
  {/if}

  {#if plates}
    <section>
      <h2>Number plates</h2>
      {#if cars.length || away.length}
        <div class="card plates">
          {#each cars as car (plainPlate(car.text))}
            <div class="car">
              <a href={link(car.last)} title="Play the recording"><img src={plateUrl(car.last.id)} alt="" loading="lazy" /></a>
              <span class="what">
                <b class="digits">{car.name ?? car.text}</b>
                <span class="small mute digits"
                  >{car.name ? `${car.text}, ` : ""}{camera(car.last.camera)}, {moment(car.last.start_ms, time.now)}</span
                >
              </span>
              <a class="button" href="#events?plate={plainPlate(car.text)}">{car.count} {car.count === 1 ? "event" : "events"}</a>
              {#if !watches}
                <button class="button" type="button" onclick={() => nameCar(car.text, car.name, car.last)}>{car.name ? "Edit" : "Name"}</button>
              {/if}
            </div>
          {/each}
          {#each away as p (p.text)}
            <div class="car">
              <span class="none"></span>
              <span class="what"><b>{p.name}</b><span class="small mute digits">{p.text}, not seen lately</span></span>
              {#if !watches}<button class="button" type="button" onclick={() => nameCar(p.text, p.name)}>Edit</button>{/if}
            </div>
          {/each}
        </div>
      {:else}
        <p class="mute">None so far. A plate has to be about 100 pixels wide in the recording to be read.</p>
      {/if}
    </section>
  {/if}
{/if}

<dialog bind:this={naming} class="card" aria-labelledby="naming">
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void give();
    }}
  >
    <h2 id="naming">{plate ? "Whose car is it?" : face && isPet(face) ? "Which one is it?" : "Who is it?"}</h2>
    {#if shown}<img class={plate ? "plate" : "large"} src={plate ? plateUrl(shown.id) : faceUrl(shown.id)} alt="" />{/if}
    {#if plate}<p class="mute digits">{plate}</p>{/if}
    {#if face && others.length}
      <div class="chips">
        {#each others as p (p.id)}
          <button class="button" type="button" disabled={busy} onclick={() => give(p)}>{p.name}</button>
        {/each}
      </div>
    {/if}
    {#if face}
      <p class="small mute">{isPet(face) ? "Not yours, or hard to see?" : "Blurred, or on a television?"} Delete it. The event stays.</p>
    {/if}
    <input
      class="input"
      aria-label="Name"
      maxlength="60"
      placeholder={plate ? "Such as Our car" : others.length ? (face && isPet(face) ? "Another one" : "Somebody else") : "Name"}
      bind:value={name}
    />
    {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
    <div class="row end">
      {#if shown}<a class="link small" href={link(shown)}>Play the recording</a>{/if}
      <button class="button" type="button" onclick={() => naming?.close()}>Cancel</button>
      {#if face}
        {const e = $derived(face)}
        <button class="button" type="button" disabled={busy} onclick={() => refuse(e, naming)}>Delete</button>
      {/if}
      {#if plate && known?.plates.some((p) => plainPlate(p.text) === plainPlate(plate))}
        <button class="button" type="button" disabled={busy} onclick={() => act(() => forgetPlate(plate), naming)}>Forget</button>
      {/if}
      <button class="button main" type="submit" disabled={busy || !name.trim()}>Save</button>
    </div>
  </form>
</dialog>

<dialog bind:this={adding} class="card" aria-labelledby="adding">
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void act(async () => (chosen = await addPerson(name)), adding).then(() => {
        const added = !problem && person;
        if (added) edit(added);
      });
    }}
  >
    <h2 id="adding">Add a person</h2>
    <input class="input" aria-label="Name" maxlength="60" placeholder="Name" bind:value={name} />
    {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
    <div class="row end">
      <button class="button" type="button" onclick={() => adding?.close()}>Cancel</button>
      <button class="button main" type="submit" disabled={busy || !name.trim()}>Next</button>
    </div>
  </form>
</dialog>

<dialog bind:this={editing} class="card" aria-labelledby="editing">
  {#if person}
    {const p = $derived(person)}
    <h2 id="editing">{p.name}</h2>
    {#if removing}
      <p class="mute">The name and {p.pictures.length === 1 ? "the picture" : "all pictures"} of {p.name} are removed. Events stay.</p>
      <div class="row end">
        <button class="button" type="button" onclick={() => (removing = false)}>Keep</button>
        <button class="button main" type="button" disabled={busy} onclick={() => act(() => forget(removePerson(p.id)), editing)}>Remove</button>
      </div>
    {:else}
      <div class="pictures">
        {#each p.pictures as n (n)}
          <span class="one">
            <img src={pictureUrl(n)} alt="" />
            <button class="cross" type="button" aria-label="Remove this picture" title="Remove this picture" disabled={busy} onclick={() => act(() => forget(removePicture(n)))}
              ><Icon name="close" size={16} /></button
            >
            {#if known?.faceless.includes(n)}<span class="small red">No face</span>{/if}
          </span>
        {/each}
        {#if !p.pet}
          <label class="more" title="Add pictures">
            <Icon name="plus" /><span class="small">Add</span>
            <input type="file" class="hidden" accept="image/*" multiple disabled={busy} onchange={(e) => upload(e.currentTarget)} />
          </label>
        {/if}
      </div>
      <p class="small mute">
        {p.pet
          ? "More pictures come from the cats and dogs without a name. Three to five from different sides are good."
          : "One face on each picture, from different sides. Pictures from the camera itself work best."}
      </p>
      {#if lately.length}
        <p class="small">Lately recognised. Is one wrong? Press it.</p>
        <div class="pictures">
          {#each lately as e (e.id)}
            <button
              class="seen"
              type="button"
              title={`${camera(e.camera)}, ${moment(e.start_ms, time.now)}`}
              onclick={() => {
                editing?.close();
                nameFace(e);
              }}><img src={faceUrl(e.id)} alt="Recognised at {camera(e.camera)}" loading="lazy" /></button
            >
          {/each}
        </div>
      {/if}
      <form
        onsubmit={(e) => {
          e.preventDefault();
          void act(() => renamePerson(p.id, name), editing);
        }}
      >
        <input class="input" aria-label="Name" maxlength="60" bind:value={name} />
        {#if problem}<p class="small red" role="alert">{problem}</p>{/if}
        <div class="row end">
          <button class="button" type="button" onclick={() => (removing = true)}>Remove</button>
          {#if name.trim() && name !== p.name}
            <button class="button main" type="submit" disabled={busy}>Save</button>
          {:else}
            <button class="button main" type="button" onclick={() => editing?.close()}>Done</button>
          {/if}
        </div>
      </form>
    {/if}
  {/if}
</dialog>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
  }
  section + section {
    margin-top: 12px;
  }
  .trouble {
    padding: 12px 16px;
  }
  .link {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(250px, 100%), 1fr));
    gap: 14px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    gap: 12px;
    padding: 14px;
  }
  img {
    display: block;
    object-fit: cover;
    background: var(--fill);
  }
  .faces {
    display: flex;
    gap: 6px;
    height: 56px;
  }
  .faces img,
  .blank {
    width: 56px;
    height: 56px;
    border-radius: 10px;
  }
  .blank {
    display: grid;
    place-items: center;
    background: var(--fill);
    --behind: var(--fill);
  }
  .text {
    display: grid;
    overflow-wrap: anywhere;
  }
  b {
    font-weight: 500;
  }
  .row,
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .end {
    justify-content: flex-end;
  }
  .end .link {
    margin-right: auto;
  }
  .strangers {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
    gap: 12px;
  }
  .face {
    display: grid;
    padding: 0 0 8px;
    overflow: hidden;
    text-align: left;
    cursor: pointer;
  }
  .face:hover {
    border-color: var(--edge);
  }
  .face img {
    width: 100%;
    aspect-ratio: 1;
    margin-bottom: 6px;
  }
  .face span {
    padding: 0 10px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .plates {
    padding: 4px 16px;
  }
  .car {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 0;
  }
  .car + .car {
    border-top: 1px solid var(--line);
  }
  .car img,
  .none {
    width: 112px;
    height: 40px;
    border-radius: 8px;
    background: var(--fill);
    object-fit: contain;
  }
  .what {
    flex: 1;
    display: grid;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .empty {
    display: grid;
    gap: 8px;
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
    overflow-wrap: anywhere;
  }
  dialog[open],
  dialog form {
    display: grid;
    gap: 14px;
  }
  .large {
    width: 128px;
    height: 128px;
    border-radius: 16px;
  }
  .plate {
    max-width: 100%;
    max-height: 90px;
    border-radius: 10px;
  }
  .pictures {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(84px, 1fr));
    gap: 10px;
    max-height: 44dvh;
    overflow-y: auto;
  }
  .one,
  .stranger {
    position: relative;
  }
  .stranger .face {
    width: 100%;
  }
  .one img,
  .seen img,
  .more {
    width: 100%;
    aspect-ratio: 1;
    border-radius: 12px;
  }
  .seen {
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }
  .cross {
    position: absolute;
    top: 4px;
    right: 4px;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: rgb(17 17 19 / 0.72);
    color: #fff;
    cursor: pointer;
  }
  .more {
    position: relative;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 2px;
    border: 1px dashed var(--edge);
    cursor: pointer;
  }
  .more:focus-within {
    outline: 2px solid var(--ink);
  }
  @media (max-width: 760px) {
    .car {
      flex-wrap: wrap;
    }
    .car img,
    .none {
      width: 84px;
    }
    .what {
      flex-basis: calc(100% - 100px);
    }
  }
</style>
