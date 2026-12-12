<script module lang="ts">
  export const refreshPath = "M16 8a6 6 0 1 0 .3 4M16 4v4h-4";
</script>

<script lang="ts">
  import { tooltip } from "./tooltip";
  let {
    action,
    label,
    disabled = false,
    onclick,
  }: {
    action: "delete" | "copy" | "edit" | "folder" | "refresh" | "close";
    label: string;
    disabled?: boolean;
    onclick: (event: MouseEvent) => void;
  } = $props();
  const icons = {
    refresh: refreshPath,
    close: "M5 5l10 10M15 5 5 15",
    delete: "M4 6h12 M8 6V4h4v2 M6 6l.7 10h6.6L14 6 M9 9v4 M11 9v4",
    copy: "M7 7h9v9H7z M4 13V4h9",
    edit: "m5 12 7.7-7.7a1.2 1.2 0 0 1 1.7 0l1.3 1.3a1.2 1.2 0 0 1 0 1.7L8 15l-4 1 1-4z M11.7 5.3l3 3",
    folder: "M4 7V5.5h4l1.6 1.8H16v2 M5.5 9.2h11.7l-2 6.3H3.4l2.1-6.3Z",
  };
</script>

<button
  type="button"
  class="action-icon"
  class:plain={action === "refresh" || action === "close"}
  class:danger={action === "delete"}
  aria-label={label}
  use:tooltip={label}
  {disabled}
  {onclick}
>
  <svg viewBox="0 0 20 20" aria-hidden="true"><path d={icons[action]} /></svg>
</button>

<style>
  .action-icon {
    display: grid;
    place-items: center;
    flex: 0 0 34px;
    width: 34px;
    height: 34px;
    padding: 0;
    border-radius: 50%;
    color: var(--muted);
    background: transparent;
    transition:
      background-color var(--motion-menu) var(--motion-ease-out),
      color var(--motion-menu) var(--motion-ease-out),
      border-color var(--motion-menu) var(--motion-ease-out),
      scale var(--motion-feedback) var(--motion-ease-out);
  }
  .action-icon:hover:not(:disabled),
  .action-icon:focus-visible {
    color: var(--action-positive);
    background: var(--action-positive-bg);
    border-color: var(--action-positive);
  }
  .action-icon.danger:hover:not(:disabled),
  .action-icon.danger:focus-visible {
    color: var(--danger);
    background: var(--danger-bg);
    border-color: var(--danger);
  }
  .action-icon:active:not(:disabled) {
    scale: var(--motion-press);
  }
  .action-icon.plain {
    border: 0;
    border-radius: var(--radius-control);
    color: var(--ink);
  }
  .action-icon.plain:hover:not(:disabled),
  .action-icon.plain:focus-visible {
    color: var(--accent);
    background: var(--accent-subtle);
  }
  svg {
    width: 19px;
    height: 19px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.45;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
