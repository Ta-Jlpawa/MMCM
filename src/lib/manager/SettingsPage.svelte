<script lang="ts">
  import { untrack } from "svelte";
  import Modal from "../components/Modal.svelte";
  import Dropdown from "../components/Dropdown.svelte";
  import TitleBar from "./TitleBar.svelte";
  import InfoHint from "../components/InfoHint.svelte";
  import ResetSettingButton from "./ResetSettingButton.svelte";
  import PlatformSettings from "./PlatformSettings.svelte";
  import {
    concurrencyOptions,
    modpackImportSettings,
    modpackSettingsError,
    type ModpackImportToggle,
    setModpackDownloadConcurrency,
    setModpackImportSetting,
  } from "./modpackSettings";
  const importOptions: {
    key: ModpackImportToggle;
    label: string;
    help: string;
  }[] = [
    {
      key: "segmentedDownloads",
      label: "大文件分段下载",
      help: "1 MiB 及以上的模组可分段下载。程序按文件大小和空闲连接自动分段，每个模组最多使用 4 个连接。",
    },
    {
      key: "autoInstallMinecraft",
      label: "自动安装Minecraft本体",
      help: "自动安装整合包指定的游戏本体、运行库和资源。关闭后仅复用已有文件，仍导入模组和配置，缺少的环境需要自行补装。",
    },
    {
      key: "autoInstallLoader",
      label: "自动安装加载器",
      help: "自动安装整合包指定的精确加载器。关闭后不安装加载器；若安装器所需本体或 Java 不可用，也会跳过安装并提示自行补装。",
    },
    {
      key: "autoDownloadJava",
      label: "自动下载Java版本",
      help: "缺少合适的本机 Java 时，提供受管版本下载确认。默认关闭；关闭后不会查询或下载 Java 发行物。设置在下一次导入时生效。",
    },
  ];
  import { manager } from "./api";
  import { formatError } from "./errors";
  import type { LibraryIntent } from "../generated/Library";
  import {
    glassEnabled,
    appearanceBusy,
    appearanceError,
    setGlass,
    backgroundOpacity,
    setBackgroundOpacity,
    colorMode,
    setColorMode,
    appearanceDefaults,
    resettableSettings,
    resetAllSettings,
  } from "./appearance";
  import type { ColorMode } from "./appearance";
  const colorModes: { value: ColorMode; label: string }[] = [
    { value: "system", label: "跟随系统" },
    { value: "light", label: "浅色" },
    { value: "dark", label: "深色" },
  ];
  import {
    showDevelopmentVersions,
    setShowDevelopmentVersions,
    versionsLoading,
    versionListStatus,
    versionPreferencesError,
    updateMinecraftVersions,
  } from "./minecraftVersions";
  let {
    busy,
    libraryPath,
    residuals,
    propose,
    onmessage,
  }: {
    busy: boolean;
    libraryPath: string;
    residuals: string[];
    propose: (intent: LibraryIntent) => Promise<void>;
    onmessage: (message: string) => void;
  } = $props();
  let newLibraryPath = $state(untrack(() => libraryPath)),
    resetSettingsOpen = $state(false),
    error = $state("");
  let previousPath = untrack(() => libraryPath);
  $effect(() => {
    if (libraryPath !== previousPath) {
      previousPath = libraryPath;
      newLibraryPath = libraryPath;
    }
  });
  async function perform(work: () => Promise<void>) {
    error = "";
    try {
      await work();
    } catch (e) {
      error = formatError(e);
    }
  }
  async function pickDirectory() {
    await perform(async () => {
      const paths = await manager.pick(true);
      if (paths[0]) newLibraryPath = paths[0];
    });
  }
  async function restoreSettings() {
    await perform(async () => {
      if (await resetAllSettings()) {
        resetSettingsOpen = false;
        onmessage("已恢复全部默认设置。");
      }
    });
  }
</script>

{#if error}<p class="banner error" role="alert">{error}</p>{/if}
<div class="settings-panel">
  <section
    class="settings-card settings-appearance"
    aria-labelledby="personalization-heading"
  >
    <h2 id="personalization-heading">个性化</h2>
    <div class="theme-heading">
      <span>界面主题</span>
      <strong>默认主题</strong>
    </div>
    <fieldset class="theme-options">
      <legend>显示模式</legend>
      {#each colorModes as option (option.value)}
        <label class="theme-option">
          <input
            type="radio"
            name="color-mode"
            value={option.value}
            checked={$colorMode === option.value}
            onchange={() => setColorMode(option.value)}
          />
          <span
            class="theme-preview"
            data-preview={option.value}
            aria-hidden="true"><span></span></span
          >
          <span class="theme-option-label">{option.label}</span>
        </label>
      {/each}
    </fieldset>
    <div class="appearance-setting">
      <div class="setting-label">
        <strong id="glass-label">毛玻璃效果</strong>
        <InfoHint
          label="毛玻璃效果"
          text="侧栏采用更厚重的磨砂背景，内容区更加通透。关闭后使用普通背景。"
          descriptionId="glass-description"
        />
      </div>
      <button
        class="switch"
        role="switch"
        aria-checked={$glassEnabled}
        aria-labelledby="glass-label"
        aria-describedby="glass-description"
        disabled={$appearanceBusy}
        onclick={() => setGlass(!$glassEnabled)}><span></span></button
      >
    </div>
    <div class="opacity-setting">
      <div class="setting-heading">
        <label for="background-opacity">背景不透明度</label><InfoHint
          label="背景不透明度"
          text="仅在毛玻璃开启时生效；数值越大，背景越不透明。"
          descriptionId="opacity-help"
        /><output for="background-opacity">{$backgroundOpacity}%</output
        ><ResetSettingButton
          label="背景不透明度"
          disabled={$appearanceBusy ||
            $backgroundOpacity === appearanceDefaults.backgroundOpacity}
          onreset={resettableSettings.backgroundOpacity}
        />
      </div>
      <input
        id="background-opacity"
        aria-describedby="opacity-help"
        type="range"
        min="35"
        max="100"
        step="1"
        value={$backgroundOpacity}
        disabled={!$glassEnabled}
        oninput={(e) => setBackgroundOpacity(+e.currentTarget.value, false)}
        onchange={(e) => setBackgroundOpacity(+e.currentTarget.value)}
      />
    </div>
    {#if $appearanceError}<p class="appearance-error" role="status">
        {$appearanceError}
      </p>{/if}
  </section>
  <section class="settings-card">
    <h2>整合包导入</h2>
    <div class="appearance-setting">
      <div class="setting-label">
        <strong>下载并发数</strong>
        <InfoHint label="下载并发数" text="导入时同时下载的请求数，文件和分段共用名额。默认 12，可设为 1 至 32，下次导入生效。" />
      </div>
      <Dropdown
        label="下载并发数"
        hideLabel
        inline
        bind:value={() => String($modpackImportSettings.downloadConcurrency), setModpackDownloadConcurrency}
        options={concurrencyOptions}
      />
    </div>
    {#each importOptions as option}
      <div class="appearance-setting">
        <div class="setting-label">
          <strong id={`pack-${option.key}`}>{option.label}</strong>
          <InfoHint
            label={option.label}
            text={option.help}
            descriptionId={`pack-${option.key}-help`}
          />
        </div>
        <button
          class="switch"
          role="switch"
          aria-checked={$modpackImportSettings[option.key]}
          aria-labelledby={`pack-${option.key}`}
          aria-describedby={`pack-${option.key}-help`}
          onclick={() =>
            setModpackImportSetting(
              option.key,
              !$modpackImportSettings[option.key],
            )}><span></span></button
        >
      </div>
    {/each}
    {#if $modpackSettingsError}<p class="appearance-error" role="alert">
        {$modpackSettingsError}
      </p>{/if}
  </section>
  <section class="settings-card">
    <h2>MC 版本列表</h2>
    <div class="setting-label">
      <label class="check"
        ><input
          type="checkbox"
          aria-describedby="development-versions-help"
          checked={$showDevelopmentVersions}
          onchange={(event) =>
            setShowDevelopmentVersions(event.currentTarget.checked)}
        />显示快照及历史测试版</label
      ><InfoHint
        label="显示快照及历史测试版"
        text="适用于所有 MC 版本选择和模组库筛选。默认仅显示正式版，当前已选版本始终保留。"
        descriptionId="development-versions-help"
      />
    </div>
    <div class="toolbar">
      <button
        disabled={$versionsLoading}
        onclick={() => updateMinecraftVersions(true)}
        >{$versionsLoading ? "正在更新…" : "更新官方版本列表"}</button
      ><span role="status">{$versionListStatus}</span>
    </div>
    {#if $versionPreferencesError}<p class="appearance-error" role="status">
        {$versionPreferencesError}
      </p>{/if}
  </section>
  <section class="settings-card settings-platform">
    <h2>模组平台设置</h2>
    <PlatformSettings />
  </section>
  <section class="settings-card">
    <h2>模组库位置</h2>
    <div class="directory-setting">
      <div class="setting-label">
        <label for="library-directory">独立模组库目录</label>
        <InfoHint
          label="独立模组库目录"
          text="默认位于程序目录内。切换位置会复制现有库文件，旧位置由你单独管理。"
          descriptionId="library-directory-help"
        />
      </div>
      <input
        id="library-directory"
        aria-describedby="library-directory-help"
        bind:value={newLibraryPath}
      />
    </div>
    <div class="toolbar">
      <button disabled={busy} onclick={() => pickDirectory()}>选择目录</button>
      <button
        class="primary"
        disabled={busy || !newLibraryPath.trim()}
        onclick={() => propose({ kind: "libraryRoot", path: newLibraryPath })}
        >预览切换位置</button
      >
      <button
        onclick={() =>
          perform(async () => {
            await manager.open(null);
          })}>打开模组库</button
      >
    </div>
  </section>
  <section class="settings-card">
    <h2>恢复设置</h2>
    <div>
      <button
        disabled={busy || $appearanceBusy}
        onclick={() => (resetSettingsOpen = true)}>恢复全部默认设置</button
      >
    </div>
  </section>
  {#if residuals.length}
    <section class="settings-card">
      <h2>执行残留材料</h2>
      <p>
        这些目录可能包含失败或中断操作的回退材料。请核对其中 pending.json /
        failure.txt 和实际文件后处理。
      </p>
      {#each residuals as path}
        <p class="mono">{path}</p>
      {/each}
    </section>
  {/if}
</div>
<Modal
  bind:open={resetSettingsOpen}
  title="恢复全部默认设置"
  busy={busy || $appearanceBusy}
  windowTitlebar={settingsBar}
>
  <p>
    显示模式将恢复为跟随系统，毛玻璃将开启，背景不透明度将恢复为 {appearanceDefaults.backgroundOpacity}%。整合包导入、MC
    版本列表和下载源也将恢复默认。
  </p>
  <p>
    模组库位置、游戏目录、实例路径、API Key 以及模组和 Mod 组数据均保持不变。
  </p>
  {#if $versionPreferencesError}<p class="appearance-error" role="status">
      {$versionPreferencesError}
    </p>{/if}
  {#if $appearanceError}<p class="appearance-error" role="status">
      {$appearanceError}
    </p>{/if}
  <div class="dialog-actions">
    <button
      disabled={busy || $appearanceBusy}
      onclick={() => (resetSettingsOpen = false)}>取消</button
    ><button
      class="primary"
      disabled={busy || $appearanceBusy}
      onclick={restoreSettings}>确认恢复</button
    >
  </div>
</Modal>
{#snippet settingsBar()}<TitleBar section="设置" />{/snippet}
