<script lang="ts">
  import { tr } from "../i18n";
  import { tooltip } from "./tooltip";
  let {
    label,
    text,
    descriptionId,
  }: { label: string; text: string; descriptionId?: string } = $props();
</script>

<button
  type="button"
  class="info-hint"
  aria-label={tr("common.moreAbout", { name: label })}
  use:tooltip={text}
>
  <svg
    viewBox="0 0 16 16"
    aria-hidden="true"
    fill="none"
    stroke="currentColor"
    stroke-width="1.4"
    stroke-linecap="round"
    ><circle cx="8" cy="8" r="6" /><path d="M8 7v4M8 4.6v.1" /></svg
  >
</button>
{#if descriptionId}
  <span id={descriptionId} class="accessible-description">{text}</span>
{/if}

<style>
  .info-hint,
  .info-hint:hover:not(:disabled),
  .info-hint:active {
    display: inline-grid;
    place-items: center;
    flex: 0 0 28px;
    width: 28px;
    height: 28px;
    padding: 6px;
    border: 0;
    border-radius: 2px;
    background: transparent;
    box-shadow: none;
    color: var(--muted);
    cursor: default;
    transition: none;
  }
  svg {
    width: 16px;
    height: 16px;
  }
  .accessible-description {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
</style>
