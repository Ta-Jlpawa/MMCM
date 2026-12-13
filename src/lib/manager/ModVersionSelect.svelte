<script lang="ts">
  import { tr } from "../i18n";
  import Dropdown from "../components/Dropdown.svelte";
  import type { OnlineCandidate } from "../generated/Online";
  let {
    candidates,
    value,
    label,
    onchange,
  }: {
    candidates: OnlineCandidate[];
    value: string;
    label: string;
    onchange: (id: string) => void;
  } = $props();
  const groups = $derived([
    { id: "release", label: tr("online.release") },
    { id: "beta", label: tr("online.beta") },
    { id: "alpha", label: tr("online.alpha") },
    { id: "unknown", label: tr("common.noChannelSpecified") },
  ]);
  const options = $derived(
    candidates.map((candidate) => ({
      value: candidate.id,
      label:
        candidate.version +
        (candidate.platform
          ? ` · ${candidate.platform === "curseforge" ? "CurseForge" : "Modrinth"}`
          : ""),
      description: candidate.comparable ? undefined : tr("common.versionsCannotBeCompared"),
      group: groups.some((group) => group.id === candidate.channel)
        ? candidate.channel
        : "unknown",
    })),
  );
</script>

<div class="mod-version-select">
  <Dropdown
    {value}
    {options}
    {label}
    {onchange}
    {groups}
    hideLabel
    searchable
    placeholder={tr("common.chooseVersion")}
    searchPlaceholder={tr("common.searchModVersions")}
    empty={tr("common.noMatchingVersions")}
  />
</div>

<style>
  .mod-version-select {
    width: min(55%, 380px);
    min-width: 0;
  }
</style>
