<script lang="ts">
  /** For how long something is kept: by itself, or a number of days. */
  interface Props {
    /** Days as text, or what `auto` and `usual` stand for. */
    value: string;
    label: string;
    /** What the value is when nothing limits it. */
    auto?: string;
    autoLabel?: string;
    /** Shows a third choice, to do as is set for all cameras. */
    usual?: string;
    /** Days that are offered first. */
    first: string;
    disabled?: boolean;
  }
  let { value = $bindable(), label, auto = "", autoLabel = "Auto", usual, first, disabled = false }: Props = $props();

  /** An empty field is no choice of anything else. */
  const EMPTY = "-";
  const mode = $derived(value === auto ? "auto" : usual !== undefined && value === "" ? "usual" : "days");
  const choices = $derived([
    ...(usual === undefined ? [] : [["usual", usual, ""]]),
    ["auto", autoLabel, auto],
    ["days", "Days", first],
  ] as [string, string, string][]);
</script>

<div class="days">
  <div class="choice" role="group" aria-label={label}>
    {#each choices as [name, text, start] (name)}
      <button type="button" {disabled} aria-pressed={mode === name} onclick={() => mode !== name && (value = start)}>{text}</button>
    {/each}
  </div>
  {#if mode === "days"}
    <label>
      <input
        class="input"
        inputmode="decimal"
        aria-label="{label}, days"
        {disabled}
        value={value === EMPTY ? "" : value}
        oninput={(e) => (value = e.currentTarget.value.trim() || EMPTY)}
      /> days
    </label>
  {/if}
</div>

<style>
  .days {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }
  /* Unlike the usual choice, the names differ in length. */
  .choice button {
    flex: none;
  }
  label {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 400;
  }
  input {
    width: 84px;
  }
</style>
