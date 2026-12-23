<script lang="ts">
  /** Something that is on or off and changes at once. */
  interface Props {
    on: boolean;
    label: string;
    disabled?: boolean;
    onchange: (on: boolean) => void;
  }
  let { on, label, disabled = false, onchange }: Props = $props();
</script>

<button type="button" role="switch" aria-checked={on} aria-label={label} title={label} {disabled} onclick={() => onchange(!on)}
  ><span></span></button
>

<style>
  button {
    flex: none;
    display: inline-flex;
    align-items: center;
    width: 52px;
    height: 44px;
    padding: 0 4px;
    border: 0;
    border-radius: 12px;
    background: none;
    cursor: pointer;
  }
  span {
    position: relative;
    width: 44px;
    height: 26px;
    border: 1px solid var(--edge);
    border-radius: 13px;
    background: var(--fill);
    transition: background 0.12s;
  }
  span::after {
    content: "";
    position: absolute;
    top: 3px;
    left: 3px;
    width: 18px;
    height: 18px;
    border-radius: 9px;
    background: var(--edge);
    transition: transform 0.12s;
  }
  button[aria-checked="true"] span {
    border-color: var(--ink);
    background: var(--ink);
  }
  button[aria-checked="true"] span::after {
    background: var(--on);
    transform: translateX(18px);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  @media (prefers-reduced-motion: reduce) {
    span,
    span::after {
      transition: none;
    }
  }
</style>
