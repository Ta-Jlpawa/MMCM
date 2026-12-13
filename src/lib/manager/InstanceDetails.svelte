<script lang="ts">
  import { tr } from "../i18n";
  import type { Selection } from "../components/selection.svelte";
  import FileChoice from "../components/FileChoice.svelte";
  import ActionMenu from "../components/ActionMenu.svelte";
  import Dropdown from "../components/Dropdown.svelte";
  import { instanceLoaders } from "./selectOptions";
  import ModFileInfo from "./ModFileInfo.svelte";
  import ModVersions from "./ModVersions.svelte";
  import { compareNames, compareVersions } from "./modInformation";
  import { loadOnlineInformation, onlineRevision } from "./online";
  import MinecraftVersionSelect from "./MinecraftVersionSelect.svelte";
  import { createLibraryBrowser } from "./libraryBrowser.svelte";
  import { createInstanceBrowser } from "./instanceBrowser.svelte";
  import type { InstanceFile, ManagedInstance } from "../generated/Library";
  import type { InstanceActionKind } from "../generated/Commands";
  let {
    form = $bindable(),
    importMods = $bindable(false),
    currentInstance,
    browser,
    listReady,
    model: libraryBrowser,
    tags,
    instanceCount,
    groupCount,
    busy,
    selection,
    actions,
  }: {
    form: ManagedInstance;
    importMods?: boolean;
    currentInstance: ManagedInstance | undefined;
    browser: ReturnType<typeof createInstanceBrowser>;
    listReady: boolean;
    model: Pick<
      ReturnType<typeof createLibraryBrowser>,
      "search" | "sort" | "page" | "label" | "versions" | "ids"
    >;
    tags: Record<string, string[]>;
    instanceCount: number;
    groupCount: number;
    busy: boolean;
    selection: Selection;
    actions: {
      pickDirectory: () => void;
      detect: () => void;
      save: () => void;
      remove: () => void;
      openFolder: (mods: boolean) => void;
      records: () => void;
      migrate: () => void;
      editStates: () => void;
      appendLibrary: () => void;
      appendGroup: () => void;
      importExternal: () => void;
      fileAction: (action: InstanceActionKind, paths: string[]) => void;
      createGroup: (paths: string[]) => void;
      copy: (paths: string[]) => void;
      enrich: (paths: string[]) => void;
      editConfig: (file: InstanceFile) => void;
    };
  } = $props();
  const files = $derived(browser.files),
    filesLoading = $derived(browser.loading),
    filesError = $derived(browser.error);
  const instanceFiltered = $derived.by(() => {
    const query = libraryBrowser.search.toLowerCase();
    const byVersion = libraryBrowser.sort === "version";
    const rows = [];
    for (const file of files) {
      const name = query || !byVersion ? libraryBrowser.label(file) : "";
      if (query) {
        const text = `${name} ${file.name} ${libraryBrowser.ids(file.mods).join(" ")}`;
        if (!text.toLowerCase().includes(query)) continue;
      }
      rows.push({ file, key: byVersion ? libraryBrowser.versions(file) : name });
    }
    const compare = byVersion ? compareVersions : compareNames;
    return rows.sort((a, b) => compare(a.key, b.key)).map(row => row.file);
  });
  const pageCount = $derived(
    Math.max(1, Math.ceil(instanceFiltered.length / 100)),
  );
  const pageFiles = $derived(listReady
    ? instanceFiltered.slice(libraryBrowser.page * 100, libraryBrowser.page * 100 + 100)
    : []);
  // 先按当前页合并已存信息查询，避免每批新增行都触发整份列表重新排序。
  $effect(() => {
    $onlineRevision;
    for (const file of pageFiles) loadOnlineInformation(file.sha256);
  });
  const batchSize = 16;
  let rendered = $state(batchSize);
  const pageLength = $derived(pageFiles.length);
  $effect.pre(() => {
    const total = pageLength;
    // 在新页提交 DOM 前重置批次，搜索和切换排序也可能替换整页。
    libraryBrowser.page;
    libraryBrowser.search;
    libraryBrowser.sort;
    let limit = batchSize;
    rendered = limit;
    let frame = 0;
    function more() {
      limit += batchSize;
      rendered = limit;
      if (limit < total) frame = requestAnimationFrame(more);
    }
    if (limit < total) frame = requestAnimationFrame(more);
    return () => cancelAnimationFrame(frame);
  });
  function choose(label: string, apply: (paths: string[]) => void) {
    return () => selection.start({
      label,
      page: () => pageFiles.map(f => f.path),
      apply,
    });
  }
</script>

<details class="instance-information" open={!form.id}>
  <summary>{tr("instances.instanceDetailsAndFolders")}</summary>
  <div class="form-grid">
    <label>{tr("common.name")}<input bind:value={form.name} /> </label>
    <label>{tr("instances.gameFolder")}<input bind:value={form.directory} /> </label>
    <button disabled={busy} onclick={actions.pickDirectory}>{tr("common.chooseGameFolder")}</button
    >
    <button disabled={busy || !form.directory} onclick={actions.detect}
      >{tr("instances.detectEnvironment")}</button
    >
    <MinecraftVersionSelect
      bind:value={form.environment.minecraftVersion}
      onchange={() => (form.environment.manual = true)}
    />
    <Dropdown
      label={tr("common.loader")}
      bind:value={form.environment.loader}
      onchange={() => (form.environment.manual = true)}
      options={instanceLoaders}
    />
    <label
      >{tr("instances.loaderVersion")}<input
        bind:value={form.environment.loaderVersion}
        oninput={() => (form.environment.manual = true)}
      />
    </label>
  </div>
  {#if currentInstance}<p class="instance-mods-path">
      <span>{tr("instances.modsFolder")}</span>
      <span class="mono">{currentInstance.modsDirectory}</span>
    </p>{/if}
  <label class="check">
    <input
      type="checkbox"
      bind:checked={importMods}
    />{tr("instances.alsoImportModsIntoTheLibrary")}</label
  >
  <button
    class="primary"
    disabled={busy || !form.directory || !form.name}
    onclick={actions.save}>{tr("common.save")}</button
  >
</details>
{#if currentInstance}
  {@const unavailable = busy || filesLoading || !!filesError}
  <div class="toolbar instance-actions">
    <button class="primary" disabled={unavailable} onclick={actions.editStates}>{tr("instances.manageMods")}</button>
    <ActionMenu label={tr("instances.addMods")} disabled={busy} items={[
      { id: "addFromLibrary", label: tr("common.addFromLibrary"), run: actions.appendLibrary },
      { id: "addModGroup", label: tr("instances.addModGroup"), run: actions.appendGroup, disabled: !groupCount },
      { id: "addLocalFiles", label: tr("instances.addLocalFiles"), run: actions.importExternal },
    ]} />
    <ActionMenu label={tr("instances.bulkActions")} disabled={unavailable || !listReady || !files.length} items={[
      { id: "importToLibrary", label: tr("instances.importToLibrary"), run: choose(tr("instances.importToLibrary"), paths => actions.fileAction("import", paths)) },
      { id: "createGroup", label: tr("instances.createGroup"), run: choose(tr("instances.createGroup"), actions.createGroup) },
      { id: "copyToInstance", label: tr("common.copyToInstance"), run: choose(tr("common.copyToInstance"), actions.copy), disabled: instanceCount < 2 },
      { id: "fetchModInfo", label: tr("common.fetchModInfo"), run: choose(tr("common.fetchModInfo"), actions.enrich) },
      { id: "delete", label: tr("common.delete"), run: choose(tr("instances.deleteModsFromInstance"), paths => actions.fileAction("remove", paths)), danger: true },
    ]} />
    <span class="spacer"></span>
    <ActionMenu label={tr("instances.manageInstance")} items={[
      { id: "modsFolderLabel", label: tr("instances.modsFolderLabel"), run: () => actions.openFolder(false) },
      { id: "modsFolder", label: tr("instances.modsFolder"), run: () => actions.openFolder(true) },
      { id: "history", label: tr("instances.history"), run: actions.records },
      { id: "migrateSettingsAndData", label: tr("common.migrateSettingsAndData"), run: actions.migrate, disabled: busy || instanceCount < 2 },
      { id: "deleteInstance", label: tr("common.deleteInstance"), run: actions.remove, disabled: busy, danger: true },
    ]} />
  </div>
  <div class="filters">
    <label class="grow"
      >{tr("common.search")}<input
        bind:value={libraryBrowser.search}
        oninput={() => (libraryBrowser.page = 0)}
        placeholder={tr("instances.nameOrModID")}
      />
    </label>
  </div>
  {#if filesLoading || !listReady}<p class="muted" role="status">
      {files.length ? tr("instances.checkingForFileChanges") : tr("instances.readingInstanceMods")}
    </p>{/if}
  {#if filesError}<div class="banner error" role="alert">
      {tr("instances.refreshToRetryTheListMay", { reason: filesError })}
    </div>{/if}
  <div class="file-panel instance-files" aria-busy={filesLoading || !listReady || rendered < pageFiles.length}>
    {#each pageFiles.slice(0, rendered) as f (f.path)}
      <div class="file-row">
        {#if selection.operation}
          <FileChoice {selection} id={f.path} name={f.name} />
        {/if}
        <ModFileInfo file={f} {tags} oninspect={f.mods.length && !busy && !filesLoading && !filesError ? () => actions.editConfig(f) : undefined} />
        <ModVersions file={f} />
        <span class="badge">{f.enabled ? tr("common.enabled") : tr("common.disabled")}</span>
      </div>
    {/each}{#if listReady && !files.length && !filesLoading && !filesError}
      <p class="empty">{tr("instances.thisInstanceHasNoManagedMods")}</p>
    {/if}
  </div>
  {#if listReady}{@render pagination()}{/if}{/if}

{#snippet pagination()}
  <footer class="pagination">
    <button
      disabled={libraryBrowser.page === 0}
      onclick={() => libraryBrowser.page--}>{tr("common.previous")}</button
    >
    <span>{libraryBrowser.page + 1} / {pageCount}</span>
    <button
      disabled={libraryBrowser.page + 1 >= pageCount}
      onclick={() => libraryBrowser.page++}>{tr("common.next")}</button
    >
  </footer>
{/snippet}
