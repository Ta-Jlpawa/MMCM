<script lang="ts">
  import ActionMenu from "./ActionMenu.svelte";

  let { page, ids, onchange }: {
    page: string[];
    ids: string[];
    onchange: (ids: string[]) => void;
  } = $props();
</script>

<ActionMenu label="快捷操作" items={[
  { label: "选择当前页", disabled: !page.length, run: () => onchange([...new Set([...ids, ...page])]) },
  { label: "清空选择", disabled: !ids.length, run: () => onchange([]) },
]} />
