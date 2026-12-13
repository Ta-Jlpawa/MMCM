<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { tr } from "../i18n";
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
  const sources = $derived({
    mcim: { label: tr("online.mcimCommunity"), supports: tr("online.modrinthAndCurseForgeMods") },
    modrinth: { label: tr("online.modrinthOfficial"), supports: tr("online.modrinthMods") },
    curseforge: { label: tr("online.curseforgeOfficial"), supports: tr("online.curseforgeMods") },
  });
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
  <strong>{tr("online.downloadPriority")}</strong>
  <InfoHint
    label={tr("online.downloadSources")}
    text={tr("online.enabledSourcesThatSupportThisMod")}
  />
</div>
<ol class="source-priority" aria-label={tr("online.downloadSourcesInPriorityOrder")}>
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
          aria-label={tr("online.moveUp", { name: source.label })}
          disabled={!$downloadSources || $pendingDownloadOrder || index === 0}
          onclick={() => moveSource(key, -1)}>{tr("online.moveUpLabel")}</button>
        <button
          type="button"
          aria-label={tr("online.moveDown", { name: source.label })}
          disabled={!$downloadSources || $pendingDownloadOrder || index === initialOrder.length - 1}
          onclick={() => moveSource(key, 1)}>{tr("online.moveDownLabel")}</button>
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
  <label for="curseforge-key">{tr("online.curseforgeKey")}</label>
  <InfoHint
    label={tr("online.curseforgeKey")}
    text={tr("online.theOfficialCurseForgeSourceRequiresA")}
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
    ? tr("online.savedEnterANewKeyTo")
    : tr("online.enterCurseForgeDeveloperAPIKey")}
  disabled={platformBusy}
  aria-describedby="platform-status platform-error"
/>
<div class="toolbar">
  <button
    disabled={platformBusy || !apiKey.trim()}
    onclick={() => platformAction("save")}>{tr("common.save")}</button
  >
  <button
    disabled={platformBusy || !platformStatus?.configured || !!apiKey}
    onclick={() => platformAction("validate")}>{tr("online.verify")}</button
  >
  <button
    disabled={platformBusy || !platformStatus?.configured}
    onclick={() => platformAction("clear")}>{tr("online.clear")}</button
  >
</div>
<p id="platform-status" role="status">
  {platformBusy ? tr("online.working") : uiText(platformStatus?.message ?? "") || tr("online.loadingPlatformSettings")}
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
