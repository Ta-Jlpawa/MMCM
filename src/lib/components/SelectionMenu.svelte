<script lang="ts">
  import { tr } from "../i18n";
  import ActionMenu from "./ActionMenu.svelte";

  let { page, ids, onchange }: {
    page: string[];
    ids: string[];
    onchange: (ids: string[]) => void;
  } = $props();
</script>

<ActionMenu label={tr("selection.quickActions")} items={[
  { id: "selectPage", label: tr("selection.selectPage"), disabled: !page.length, run: () => onchange([...new Set([...ids, ...page])]) },
  { id: "clear", label: tr("selection.clear"), disabled: !ids.length, run: () => onchange([]) },
]} />
