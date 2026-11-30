<script lang="ts">
  import { tooltip } from "../components/tooltip";
  let {
    label,
    disabled = false,
    onreset,
  }: { label: string; disabled?: boolean; onreset: () => unknown } = $props();
</script>

<button
  type="button"
  class="reset-setting"
  aria-label={`恢复${label}默认值`}
  use:tooltip={`恢复${label}默认值`}
  {disabled}
  onclick={() => onreset()}
>
  <svg
    viewBox="0 0 16 16"
    aria-hidden="true"
    fill="none"
    stroke="currentColor"
    stroke-width="1.4"
    stroke-linecap="round"
    stroke-linejoin="round"><path d="M3 5a5 5 0 1 1-0.1 5M3 1.8V5h3.2" /></svg
  >
</button>
