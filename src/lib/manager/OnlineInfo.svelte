<script lang="ts">
  import { tr, format } from "../i18n";
  import {
    fileInformation,
    loadOnlineInformation,
    onlineRevision,
  } from "./online";
  let { hash }: { hash: string } = $props();
  $effect(() => {
    $onlineRevision;
    loadOnlineInformation(hash);
  });
  const info = $derived($fileInformation[hash]);
</script>

{#if info?.display}
  <div class="online-info">
    <strong>{info.display.name || tr("online.modInfo")}</strong>
    <p>{tr("online.version", { version: info.display.version || tr("common.unknown") })}</p>
    <p>{tr("common.mcVersionLabel", { version: format().list.format(info.display.minecraft) || tr("common.notSpecified") })}</p>
    <p>{tr("online.loader", { loader: format().list.format(info.display.loaders) || tr("common.unknown") })}</p>
    {#if info.display.description}<p>{info.display.description}</p>{/if}
  </div>
{/if}

<style>
  .online-info {
    margin-block: 12px;
    padding: 12px;
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    overflow-wrap: anywhere;
  }
  .online-info p {
    margin: 6px 0;
    font-size: 12px;
  }
</style>
