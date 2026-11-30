<script lang="ts">
  import { tooltip } from "../components/tooltip";
  import type { LibraryFile, InstanceFile } from "../generated/Library";
  import {
    fileInformation,
    loadOnlineInformation,
    onlineRevision,
  } from "./online";
  import { modInformation } from "./modInformation";
  let { file }: { file: LibraryFile | InstanceFile } = $props();
  $effect(() => {
    $onlineRevision;
    loadOnlineInformation(file.sha256);
  });
  const info = $derived(modInformation(file, $fileInformation[file.sha256]));
  const version = $derived(info.version || "版本未知");
  const minecraft = $derived(info.minecraft.join(" / ") || "未声明");
</script>

<span class="mod-versions"
  ><span use:tooltip={`模组版本：${version}`}>{version}</span><small
    use:tooltip={`MC 版本：${minecraft}`}>MC {minecraft}</small
  ></span
>
