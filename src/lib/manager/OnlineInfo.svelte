<script lang="ts">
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
    <strong>{info.display.name || "模组信息"}</strong>
    <p>版本：{info.display.version || "未知"}</p>
    <p>MC 版本：{info.display.minecraft.join("、") || "未声明"}</p>
    <p>加载器：{info.display.loaders.join("、") || "未知"}</p>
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
