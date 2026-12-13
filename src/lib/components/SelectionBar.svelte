<script lang="ts">
  import { tr } from "../i18n";
  import SelectionMenu from "./SelectionMenu.svelte";
  import type { Selection } from "./selection.svelte";

  let { selection, busy }: { selection: Selection; busy: boolean } = $props();
  function focusBar(node: HTMLDivElement) {
    node.focus({ preventScroll: true });
  }
</script>

{#if selection.operation}
  {@const action = selection.operation}
  <div class="selection-float motion-appear">
    <div class="commands" role="group" tabindex="-1" use:focusBar aria-label={action.label}>
      <div class="purpose">
        <strong>{action.single ? tr("selection.singleSelection") : tr("selection.active")}</strong>
        <span>{action.label}</span>
      </div>
      {#if !action.single}
        <SelectionMenu page={action.page()} ids={selection.ids} onchange={ids => selection.ids = ids} />
      {/if}
      <button class="primary" disabled={busy || !selection.ids.length} onclick={() => selection.confirm()}>{tr("common.confirm")}</button>
      <button onclick={() => selection.cancel()}>{tr("common.exit")}</button>
    </div>
    <div class="count" role="status">{tr("selection.selectedCount", { count: selection.ids.length })}</div>
  </div>
{/if}

<style>
  .selection-float {
    flex: none;
    display: grid;
    justify-items: center;
    gap: 5px;
    min-width: 0;
    margin-top: 10px;
  }
  .commands, .count {
    background: var(--surface);
    border: 1px solid var(--accent-line);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }
  .commands {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 7px 9px 7px 15px;
    outline: none;
  }
  .purpose { display: grid; gap: 1px; margin-right: 10px; }
  .purpose strong { color: var(--accent); }
  .purpose span, .count { font-size: 12px; color: var(--muted); }
  .count { padding: 3px 12px; border-color: var(--line); }
  .count { font-variant-numeric: tabular-nums; }
</style>
