<script lang="ts">
  import { rearrange } from "../components/motion";
  import { onMount } from "svelte";
  import InfoHint from "../components/InfoHint.svelte";
  import {
    downloadSources,
    pendingDownloadSources,
    pendingDownloadOrder,
    loadDownloadSources,
    online,
    setDownloadSource,
    moveDownloadSource,
  } from "./online";
  import { formatError } from "./errors";
  import type {
    DownloadSource,
    PlatformSettingsStatus,
  } from "../generated/Online";
  const sources = {
    mcim: { label: "MCIM 社区源", supports: "Modrinth、CurseForge 模组" },
    modrinth: { label: "Modrinth 官方", supports: "Modrinth 模组" },
    curseforge: { label: "CurseForge 官方", supports: "CurseForge 模组" },
  };
  const initialOrder: DownloadSource[] = ["mcim", "modrinth", "curseforge"];
  const id = $props.id();
  let sourcesError = $state("");
  let platformStatus = $state<PlatformSettingsStatus | null>(null),
    apiKey = $state(""),
    platformBusy = $state(false),
    platformError = $state("");
  onMount(() => {
    void loadDownloadSources().catch((e) => (sourcesError = formatError(e)));
    void online
      .settings()
      .then((s) => (platformStatus = s))
      .catch((e) => (platformError = formatError(e)));
  });
  async function toggleSource(key: DownloadSource) {
    const current = $downloadSources;
    if (!current) return;
    sourcesError = "";
    try {
      await setDownloadSource(key, !current[key]);
    } catch (e) {
      sourcesError = formatError(e);
    }
  }
  async function moveSource(key: DownloadSource, offset: -1 | 1) {
    sourcesError = "";
    try {
      await moveDownloadSource(key, offset);
    } catch (e) {
      sourcesError = formatError(e);
    }
  }
  async function platformAction(action: "save" | "clear" | "validate") {
    if (platformBusy) return;
    platformBusy = true;
    platformError = "";
    try {
      platformStatus =
        action === "validate"
          ? await online.validateKey()
          : await online.saveKey(action === "clear" ? null : apiKey);
      if (action !== "validate") apiKey = "";
    } catch (e) {
      platformError = formatError(e);
      try {
        platformStatus = await online.settings();
      } catch {
        /* 保留原状态及错误。 */
      }
    } finally {
      platformBusy = false;
    }
  }
</script>

<div class="setting-label">
  <strong>下载源优先级</strong>
  <InfoHint
    label="下载源"
    text="从上到下按优先级尝试已开启且支持该模组的平台来源。MCIM 无需 CurseForge API Key。"
  />
</div>
<ol class="source-priority" aria-label="下载源，从高到低">
  {#each $downloadSources?.priority ?? initialOrder as key, index (key)}
    {@const source = sources[key]}
    <li class="appearance-setting source-row" animate:rearrange>
      <div class="source-title">
        <strong id={`${id}-${key}`}>{source.label}</strong>
        <small>{source.supports}</small>
      </div>
      <div class="source-controls">
        <button
          type="button"
          aria-label={`${source.label}上移`}
          disabled={!$downloadSources || $pendingDownloadOrder || index === 0}
          onclick={() => moveSource(key, -1)}>上移</button>
        <button
          type="button"
          aria-label={`${source.label}下移`}
          disabled={!$downloadSources || $pendingDownloadOrder || index === initialOrder.length - 1}
          onclick={() => moveSource(key, 1)}>下移</button>
        <button
          class="switch source-switch"
          type="button"
          role="switch"
          aria-labelledby={`${id}-${key}`}
          aria-checked={$downloadSources?.[key] ?? false}
          aria-busy={$pendingDownloadSources.has(key)}
          disabled={!$downloadSources || $pendingDownloadSources.has(key)}
          onclick={() => toggleSource(key)}><span></span></button>
      </div>
    </li>
  {/each}
</ol>
{#if sourcesError}<p class="appearance-error" role="alert">
    {sourcesError}
  </p>{/if}

<div class="setting-label">
  <label for="curseforge-key">CurseForge API Key</label>
  <InfoHint
    label="CurseForge API Key"
    text="CurseForge 官方源需要开发者 API Key。可在 CurseForge Support 的 About the CurseForge API and How to Apply for a Key 页面申请。密钥由当前 Windows 用户加密保存，换机或换用户可能需要重新输入。"
  />
</div>
<input
  id="curseforge-key"
  type="password"
  autocomplete="new-password"
  spellcheck="false"
  maxlength="1024"
  bind:value={apiKey}
  placeholder={platformStatus?.configured
    ? "已保存；输入新密钥可替换"
    : "输入 CurseForge 开发者 API Key"}
  disabled={platformBusy}
  aria-describedby="platform-status platform-error"
/>
<div class="toolbar">
  <button
    disabled={platformBusy || !apiKey.trim()}
    onclick={() => platformAction("save")}>保存</button
  >
  <button
    disabled={platformBusy || !platformStatus?.configured || !!apiKey}
    onclick={() => platformAction("validate")}>验证</button
  >
  <button
    disabled={platformBusy || !platformStatus?.configured}
    onclick={() => platformAction("clear")}>清除</button
  >
</div>
<p id="platform-status" role="status">
  {platformBusy ? "正在处理…" : platformStatus?.message || "正在读取平台设置…"}
</p>
<p id="platform-error" class="appearance-error" role="alert">{platformError}</p>

<style>
  .source-priority {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .source-row { gap: 12px; }
  .source-title {
    display: grid;
    gap: 2px;
  }
  .source-controls {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .source-controls button:not(.switch) {
    padding: 4px 8px;
    white-space: nowrap;
  }
  .source-switch { margin-inline-start: 4px; }
  .source-switch[aria-busy="true"] { opacity: 1; }
</style>
