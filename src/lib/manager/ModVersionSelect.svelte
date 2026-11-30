<script lang="ts">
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
  const groups = [
    { id: "release", label: "Release" },
    { id: "beta", label: "Beta" },
    { id: "alpha", label: "Alpha" },
    { id: "unknown", label: "未声明渠道" },
  ];
  const options = $derived(
    candidates.map((candidate) => ({
      value: candidate.id,
      label:
        candidate.version +
        (candidate.platform
          ? ` · ${candidate.platform === "curseforge" ? "CurseForge" : "Modrinth"}`
          : ""),
      description: candidate.comparable ? undefined : "版本号无法比较",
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
    placeholder="选择版本"
    searchPlaceholder="搜索模组版本…"
    empty="未找到匹配版本"
  />
</div>

<style>
  .mod-version-select {
    width: min(55%, 380px);
    min-width: 0;
  }
</style>
