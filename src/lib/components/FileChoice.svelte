<script lang="ts">
  import type { Selection } from "./selection.svelte";
  let { selection, id, name }: { selection: Selection; id: string; name: string } = $props();
</script>

<input
  type={selection.operation?.single ? "radio" : "checkbox"}
  checked={selection.selected.has(id)}
  aria-label={`选择 ${name}`}
  onchange={() => selection.toggle(id)}
/>
