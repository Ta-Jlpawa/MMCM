<script lang="ts">
  import Dropdown from "./Dropdown.svelte";

  type Action = {
    id: string;
    label: string;
    run: () => void;
    disabled?: boolean;
    danger?: boolean;
  };
  let { label, items, disabled = false }: {
    label: string;
    items: Action[];
    disabled?: boolean;
  } = $props();
  const options = $derived(items.map(({ id, label, disabled, danger }) => ({
    value: id, label, disabled, danger,
  })));
</script>

<Dropdown
  inline
  hideLabel
  {label}
  {options}
  {disabled}
  value=""
  placeholder={label}
  onaction={(value) => items.find(item => item.id === value)?.run()}
/>
