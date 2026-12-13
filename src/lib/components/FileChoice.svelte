<script lang="ts">
  import { tr } from "../i18n";
  import type { Selection } from "./selection.svelte";
  let { selection, id, name }: { selection: Selection; id: string; name: string } = $props();
</script>

<input
  type={selection.operation?.single ? "radio" : "checkbox"}
  checked={selection.selected.has(id)}
  aria-label={tr("common.selectLabel", { name: name })}
  onchange={() => selection.toggle(id)}
/>
