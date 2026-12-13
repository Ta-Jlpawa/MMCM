<script lang="ts">
  import { format as localeFormat, tr, languages, languageChoice, changingLanguage, setLanguage } from "../i18n";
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
  }[] = $derived([
    {
      key: "segmentedDownloads",
      label: tr("settings.segmentedDownloads"),
      help: tr("settings.modsOfAtLeast1MiB"),
    },
    {
      key: "autoInstallMinecraft",
      label: tr("settings.installMinecraftAutomatically"),
      help: tr("settings.installTheRequiredGameLibrariesAnd"),
    },
    {
      key: "autoInstallLoader",
      label: tr("settings.installLoaderAutomatically"),
      help: tr("settings.installTheExactLoaderVersionRequired"),
    },
    {
      key: "autoDownloadJava",
      label: tr("settings.downloadJavaAutomatically"),
      help: tr("settings.promptToDownloadAManagedJava"),
    },
  ]);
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
  const colorModes: { value: ColorMode; label: string }[] = $derived([
    { value: "system", label: tr("settings.system") },
    { value: "light", label: tr("settings.light") },
    { value: "dark", label: tr("settings.dark") },
  ]);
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
    onmessage: (message: () => string) => void;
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
        onmessage(() => tr("settings.allDefaultsRestored"));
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
    <h2 id="personalization-heading">{tr("settings.personalization")}</h2>
    <div class="appearance-setting">
      <Dropdown inline testId="language" label={tr("settings.language")}
        value={$languageChoice} disabled={$changingLanguage}
        options={[{value: "system", label: tr("settings.followSystem")},
          ...Object.entries($languages).map(([value, label]) => ({value, label}))]}
        onchange={setLanguage} />
      <ResetSettingButton label={tr("settings.language")} disabled={$changingLanguage || $languageChoice === "system"}
        onreset={resettableSettings.language} />
    </div>
    <div class="theme-heading">
      <span>{tr("settings.theme")}</span>
      <strong>{tr("settings.default")}</strong>
    </div>
    <fieldset class="theme-options">
      <legend>{tr("settings.appearance")}</legend>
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
        <strong id="glass-label">{tr("settings.acrylic")}</strong>
        <InfoHint
          label={tr("settings.acrylic")}
          text={tr("settings.useADenserFrostedSidebarAnd")}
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
        <label for="background-opacity">{tr("settings.backgroundOpacity")}</label><InfoHint
          label={tr("settings.backgroundOpacity")}
          text={tr("settings.availableWithAcrylicEnabledHigherValues")}
          descriptionId="opacity-help"
        /><output for="background-opacity">{localeFormat().percent.format($backgroundOpacity / 100)}</output
        ><ResetSettingButton
          label={tr("settings.backgroundOpacity")}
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
    <h2>{tr("common.modpackImport")}</h2>
    <div class="appearance-setting">
      <div class="setting-label">
        <strong>{tr("settings.concurrentDownloads")}</strong>
        <InfoHint label={tr("settings.concurrentDownloads")} text={tr("settings.concurrentRequestsSharedByFilesAnd")} />
      </div>
      <Dropdown
        label={tr("settings.concurrentDownloads")}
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
    <h2>{tr("settings.minecraftVersions")}</h2>
    <div class="setting-label">
      <label class="check"
        ><input
          type="checkbox"
          aria-describedby="development-versions-help"
          checked={$showDevelopmentVersions}
          onchange={(event) =>
            setShowDevelopmentVersions(event.currentTarget.checked)}
        />{tr("settings.showSnapshotsAndHistoricalBuilds")}</label
      ><InfoHint
        label={tr("settings.showSnapshotsAndHistoricalBuilds")}
        text={tr("settings.appliesToVersionMenusAndLibrary")}
        descriptionId="development-versions-help"
      />
    </div>
    <div class="toolbar">
      <button
        disabled={$versionsLoading}
        onclick={() => updateMinecraftVersions(true)}
        >{$versionsLoading ? tr("settings.updating") : tr("settings.updateVersionList")}</button
      ><span role="status">{tr($versionListStatus)}</span>
    </div>
    {#if $versionPreferencesError}<p class="appearance-error" role="status">
        {$versionPreferencesError}
      </p>{/if}
  </section>
  <section class="settings-card settings-platform">
    <h2>{tr("common.modPlatforms")}</h2>
    <PlatformSettings />
  </section>
  <section class="settings-card">
    <h2>{tr("settings.libraryLocation")}</h2>
    <div class="directory-setting">
      <div class="setting-label">
        <label for="library-directory">{tr("settings.modLibraryFolder")}</label>
        <InfoHint
          label={tr("settings.modLibraryFolder")}
          text={tr("settings.defaultsToTheAppFolderMoving")}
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
      <button disabled={busy} onclick={() => pickDirectory()}>{tr("settings.chooseFolder")}</button>
      <button
        class="primary"
        disabled={busy || !newLibraryPath.trim()}
        onclick={() => propose({ kind: "libraryRoot", path: newLibraryPath })}
        >{tr("settings.previewMove")}</button
      >
      <button
        onclick={() =>
          perform(async () => {
            await manager.open(null);
          })}>{tr("settings.openLibrary")}</button
      >
    </div>
  </section>
  <section class="settings-card">
    <h2>{tr("settings.resetSettings")}</h2>
    <div>
      <button
        disabled={busy || $appearanceBusy || $changingLanguage}
        onclick={() => (resetSettingsOpen = true)}>{tr("settings.restoreAllDefaults")}</button
      >
    </div>
  </section>
  {#if residuals.length}
    <section class="settings-card">
      <h2>{tr("settings.leftoverFiles")}</h2>
      <p>
        {tr("settings.theseFoldersMayContainRollbackData")}
      </p>
      {#each residuals as path}
        <p class="mono">{path}</p>
      {/each}
    </section>
  {/if}
</div>
<Modal
  bind:open={resetSettingsOpen}
  title={tr("settings.restoreAllDefaults")}
  busy={busy || $appearanceBusy}
  windowTitlebar={settingsBar}
>
  <p>
    {tr("settings.languageAndAppearanceWillFollowThe", { opacity: localeFormat().percent.format(appearanceDefaults.backgroundOpacity / 100) })}
  </p>
  <p>
    {tr("settings.yourLibraryLocationGameFoldersInstance")}
  </p>
  {#if $versionPreferencesError}<p class="appearance-error" role="status">
      {$versionPreferencesError}
    </p>{/if}
  {#if $appearanceError}<p class="appearance-error" role="status">
      {$appearanceError}
    </p>{/if}
  <div class="dialog-actions">
    <button
      disabled={busy || $appearanceBusy || $changingLanguage}
      onclick={() => (resetSettingsOpen = false)}>{tr("common.cancel")}</button
    ><button
      class="primary"
      disabled={busy || $appearanceBusy || $changingLanguage}
      onclick={restoreSettings}>{tr("settings.reset")}</button
    >
  </div>
</Modal>
{#snippet settingsBar()}<TitleBar section={tr("navigation.settings")} />{/snippet}
