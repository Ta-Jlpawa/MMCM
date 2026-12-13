<script lang="ts">
  import { tr } from "../i18n";
  import { tooltip } from "../components/tooltip";
  import ModTags from "./ModTags.svelte";
  import { modInformation } from "./modInformation";
  import {
    fileInformation,
    loadOnlineInformation,
    onlineRevision,
  } from "./online";
  import ModIcon from "./ModIcon.svelte";
  import type { LibraryFile, InstanceFile } from "../generated/Library";
  let {
    file,
    tags,
    oninspect,
  }: {
    file: LibraryFile | InstanceFile;
    tags: Record<string, string[]>;
    oninspect?: () => void;
  } = $props();
  const names: Record<string, string> = $derived({
    fabric: "Fabric",
    forge: "Forge",
    neoForge: "NeoForge",
    unknown: tr("common.unknownLoader"),
  });
  const top = $derived(file.mods.filter((m) => !m.nestedPath));
  $effect(() => {
    $onlineRevision;
    loadOnlineInformation(file.sha256);
  });
  const info = $derived(modInformation(file, $fileInformation[file.sha256]));
  const title = $derived(info.name || file.name);
  const loaders = $derived(info.loaders);
  const custom = $derived([...new Set(top.flatMap((m) => tags[m.id] || []))]);
  const badges = $derived([
    ...(loaders.length ? loaders : ["unknown"]).map((kind) => ({
      kind,
      text: names[kind] || kind,
    })),
    ...custom.map((text) => ({ kind: "custom", text })),
  ]);
</script>

<ModIcon hash={file.sha256} />
<span class="mod-info grow">
  <span class="mod-title-line">
    {#if oninspect}<button
        class="file-label mod-name"
        use:tooltip={title}
        onclick={oninspect}>{title}</button
      >{:else}<strong class="mod-name" use:tooltip={title}>{title}</strong>{/if}
    <ModTags items={badges} />
  </span>
  <small class="mod-filename" use:tooltip={file.name}>{file.name}</small>
</span>
