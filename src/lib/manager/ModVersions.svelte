<script lang="ts">
  import { tr } from "../i18n";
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
  const version = $derived(info.version || tr("common.unknownVersion"));
  const minecraft = $derived(info.minecraft.join(" / ") || tr("common.notSpecified"));
</script>

<span class="mod-versions"
  ><span use:tooltip={tr("common.modVersion", { version: version })}>{version}</span><small
    use:tooltip={tr("common.mcVersionLabel", { version: minecraft })}>MC {minecraft}</small
  ></span
>
