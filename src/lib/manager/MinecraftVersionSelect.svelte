<script lang="ts">
  import Dropdown from "../components/Dropdown.svelte";
  import {
    minecraftVersions,
    showDevelopmentVersions,
    versionsLoading,
    updateMinecraftVersions,
  } from "./minecraftVersions";

  let {
    value = $bindable<string | null>(null),
    onchange,
    label = "MC 版本",
    placeholder = "请选择 MC 版本",
    compact = false,
  }: {
    value?: string | null;
    onchange?: () => void;
    label?: string;
    placeholder?: string;
    compact?: boolean;
  } = $props();

  const versions = $derived(
    $minecraftVersions.filter(
      (version) => version.type === "release" || $showDevelopmentVersions,
    ),
  );
  const options = $derived.by(() => {
    const items: {
      value: string | null;
      label: string;
      description?: string;
    }[] = [{ value: null, label: placeholder }];
    if (value && !versions.some((version) => version.id === value)) {
      items.push({ value, label: value, description: "当前声明" });
    }
    return items.concat(
      versions.map((version) => ({ value: version.id, label: version.id })),
    );
  });
</script>

<div class="minecraft-version-setting" class:compact>
  <Dropdown
    bind:value
    {label}
    {placeholder}
    {options}
    searchable
    searchPlaceholder="搜索版本名称…"
    empty="未找到匹配版本"
    status={$versionsLoading ? "正在更新版本列表…" : ""}
    onopen={() => void updateMinecraftVersions()}
    {onchange}
  />
</div>
