<script lang="ts">
  import { tr } from "../i18n";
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
    label,
    placeholder,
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
    }[] = [{ value: null, label: placeholder ?? tr("common.chooseMCVersion") }];
    if (value && !versions.some((version) => version.id === value)) {
      items.push({ value, label: value, description: tr("common.currentDeclaration") });
    }
    return items.concat(
      versions.map((version) => ({ value: version.id, label: version.id })),
    );
  });
</script>

<div class="minecraft-version-setting" class:compact>
  <Dropdown
    bind:value
    label={label ?? tr("common.mcVersion")}
    placeholder={placeholder ?? tr("common.chooseMCVersion")}
    {options}
    searchable
    searchPlaceholder={tr("common.searchVersions")}
    empty={tr("common.noMatchingVersions")}
    status={$versionsLoading ? tr("common.updatingVersionList") : ""}
    onopen={() => void updateMinecraftVersions()}
    {onchange}
  />
</div>
