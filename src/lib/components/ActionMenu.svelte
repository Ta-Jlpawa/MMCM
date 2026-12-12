<script lang="ts">
  import Dropdown from "./Dropdown.svelte";

  type Action = {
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
  const options = $derived(items.map(({ label, disabled, danger }) => ({
    value: label, label, disabled, danger,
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
  onaction={(value) => items.find(item => item.label === value)?.run()}
/>
