<script lang="ts">
  /** Going to a day and time: quickly, by the calendar, or by typing. */
  import Icon from "./Icon.svelte";
  import { clock, dayName, fullDay, MINUTE, month, onDay, parseClock, startOfDay, withClock } from "./time.ts";

  interface Props {
    at: number;
    now: number;
    oldest: number | null;
    onpick: (ms: number) => void;
    onclose: () => void;
  }
  let { at, now, oldest, onpick, onclose }: Props = $props();

  // Playback goes on behind the panel, the choice must not move with it.
  // svelte-ignore state_referenced_locally
  const from = at;
  let day = $state(startOfDay(from));
  let shown = $state(startOfDay(from));
  let text = $state(clock(from));
  let wrong = $state(false);
  let box = $state<HTMLElement>();
  let field = $state<HTMLInputElement>();

  const calendar = $derived(month(shown));
  const first = $derived(startOfDay(oldest ?? now));
  const today = $derived(startOfDay(now));
  const title = $derived(new Date(shown).toLocaleDateString("en-US", { month: "long", year: "numeric" }));
  const earlier = from - 30 * MINUTE;
  const yesterday = onDay(from, startOfDay(from, -1));

  /** On a phone the keyboard would cover the calendar. */
  const keyboard = matchMedia("(hover: hover)").matches;
  const type = () => keyboard && field?.select();
  $effect(() => void type());

  function turn(by: number) {
    const d = new Date(shown);
    shown = new Date(d.getFullYear(), d.getMonth() + by, 1).getTime();
  }
  function submit(event: SubmitEvent) {
    event.preventDefault();
    const time = parseClock(text);
    wrong = !time || withClock(day, time) > now;
    if (time && !wrong) onpick(withClock(day, time));
    else field?.select();
  }
  function outside(event: Event) {
    const target = event.target;
    if (target instanceof Element && !box?.contains(target) && !target.closest("[data-opens-time]")) onclose();
  }
</script>

<svelte:window onpointerdown={outside} />

<div class="card" role="dialog" aria-label="Choose day and time" bind:this={box}>
  <div class="quick">
    {#each [["30 min earlier", earlier], ["Yesterday", yesterday]] as const as [name, ms] (name)}
      <button class="button" type="button" disabled={oldest === null || ms < oldest} onclick={() => onpick(ms)}>
        <span>{name}<small class="mute digits">{clock(ms, false)}</small></span>
      </button>
    {/each}
  </div>
  <div>
    <div class="month">
      <h2 aria-live="polite">{title}</h2>
      <button
        type="button"
        aria-label="Previous month"
        disabled={(calendar.days[0] ?? 0) <= first}
        onclick={() => turn(-1)}><Icon name="back" size={18} /></button
      >
      <button
        type="button"
        aria-label="Next month"
        disabled={(calendar.days.at(-1) ?? 0) >= today}
        onclick={() => turn(1)}><Icon name="next" size={18} /></button
      >
    </div>
    <div class="days">
      {#each ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] as name (name)}
        <span class="small mute">{name}</span>
      {/each}
      {#each { length: calendar.empty }, i (i)}<span></span>{/each}
      {#each calendar.days as d (d)}
        <button
          type="button"
          class={{ today: d === today }}
          aria-label={fullDay(d)}
          aria-pressed={d === day}
          disabled={d < first || d > today}
          onclick={() => {
            day = d;
            type();
          }}>{new Date(d).getDate()}</button
        >
      {/each}
    </div>
  </div>
  <form onsubmit={submit}>
    <label>
      Time on {dayName(day, now)}
      <input
        class="input digits"
        bind:this={field}
        bind:value={text}
        inputmode="numeric"
        autocomplete="off"
        aria-invalid={wrong}
        aria-describedby="hint"
      />
    </label>
    <button class="button main">Go</button>
  </form>
  <p id="hint" class={["small", wrong ? "red" : "mute"]} role={wrong ? "alert" : undefined}>
    {#if wrong}
      {parseClock(text) ? "This time has not come yet." : "Write the time like 14:30."}
    {:else if oldest !== null}
      Recordings go back to {dayName(oldest, now)}, {clock(oldest, false)}.
    {:else}
      Nothing has been recorded yet.
    {/if}
  </p>
</div>

<style>
  .card {
    display: grid;
    gap: 14px;
    padding: 16px;
    box-shadow: var(--shadow);
  }
  .quick {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }
  .quick .button {
    height: 52px;
  }
  small {
    display: block;
    margin-top: 5px;
    font-size: 13px;
    font-weight: 400;
  }
  h2 {
    flex: 1;
    font-size: 15px;
  }
  .month {
    display: flex;
    align-items: center;
    margin-bottom: 4px;
  }
  .month button {
    display: grid;
    place-items: center;
    width: 44px;
    height: 36px;
  }
  .days {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
  }
  .days span {
    line-height: 26px;
    text-align: center;
  }
  .month button,
  .days button {
    padding: 0;
    border: 1px solid transparent;
    border-radius: 8px;
    background: none;
    cursor: pointer;
  }
  .days button {
    height: 38px;
  }
  .month button:hover:not(:disabled),
  .days button:hover:not(:disabled) {
    border-color: var(--edge);
  }
  .month button:disabled,
  .days button:disabled {
    color: var(--mute);
    opacity: 0.5;
    cursor: default;
  }
  .today {
    font-weight: 700;
  }
  .days button[aria-pressed="true"] {
    background: var(--ink);
    color: var(--on);
    font-weight: 500;
  }
  form {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: end;
    gap: 8px;
  }
  label {
    display: grid;
    gap: 4px;
    font-size: 13px;
    font-weight: 500;
  }
  .input {
    font-weight: 400;
  }
  .main {
    height: 46px;
    padding: 0 22px;
  }
</style>
