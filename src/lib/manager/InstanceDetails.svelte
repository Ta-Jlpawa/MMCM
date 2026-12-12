<script lang="ts">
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
    selectedPaths = $bindable([]),
    currentInstance,
    browser,
    listReady,
    model: libraryBrowser,
    tags,
    instanceCount,
    groupCount,
    busy,
    actions,
  }: {
    form: ManagedInstance;
    importMods?: boolean;
    selectedPaths?: string[];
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
      fileAction: (action: InstanceActionKind) => void;
      createGroup: () => void;
      copy: () => void;
      enrich: () => void;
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
  function togglePath(path: string) {
    selectedPaths = selectedPaths.includes(path)
      ? selectedPaths.filter((v) => v !== path)
      : [...selectedPaths, path];
  }
</script>

<details class="instance-information" open={!form.id}>
  <summary>实例信息与目录</summary>
  <div class="form-grid">
    <label>名称<input bind:value={form.name} /> </label>
    <label>游戏目录<input bind:value={form.directory} /> </label>
    <button disabled={busy} onclick={actions.pickDirectory}>选择游戏目录</button
    >
    <button disabled={busy || !form.directory} onclick={actions.detect}
      >重新识别环境</button
    >
    <MinecraftVersionSelect
      bind:value={form.environment.minecraftVersion}
      onchange={() => (form.environment.manual = true)}
    />
    <Dropdown
      label="加载器"
      bind:value={form.environment.loader}
      onchange={() => (form.environment.manual = true)}
      options={instanceLoaders}
    />
    <label
      >加载器版本<input
        bind:value={form.environment.loaderVersion}
        oninput={() => (form.environment.manual = true)}
      />
    </label>
  </div>
  {#if currentInstance}<p class="instance-mods-path">
      <span>模组文件夹</span>
      <span class="mono">{currentInstance.modsDirectory}</span>
    </p>{/if}
  <label class="check">
    <input
      type="checkbox"
      bind:checked={importMods}
    />同时将实例内模组导入库（保留实例原文件）</label
  >
  <button
    class="primary"
    disabled={busy || !form.directory || !form.name}
    onclick={actions.save}>保存</button
  >
</details>
{#if currentInstance}<div class="toolbar">
    <button class="danger" disabled={busy} onclick={actions.remove}
      >删除实例</button
    >
    <button onclick={() => actions.openFolder(false)}>游戏文件夹</button>
    <button onclick={() => actions.openFolder(true)}>模组文件夹</button>
    <button onclick={actions.records}>操作记录</button>
    <button disabled={busy || instanceCount < 2} onclick={actions.migrate}
      >迁移设置与数据</button
    >
  </div>{/if}
{#if currentInstance}
  <div class="toolbar">
    <button
      disabled={busy || filesLoading || !!filesError}
      onclick={actions.editStates}>修改实例模组</button
    >
    <button disabled={busy} onclick={actions.appendLibrary}>从模组库追加</button
    >
    <button disabled={busy || !groupCount} onclick={actions.appendGroup}
      >追加 Mod 组</button
    >
    <button disabled={busy} onclick={actions.importExternal}
      >添加外部文件</button
    >
    <button
      disabled={busy || filesLoading || !!filesError || !selectedPaths.length}
      onclick={() => actions.fileAction("import")}>导入库</button
    >
    <button
      disabled={busy || filesLoading || !!filesError || !selectedPaths.length}
      onclick={() => actions.fileAction("remove")}>删除</button
    >
    <button
      disabled={busy || filesLoading || !!filesError || !selectedPaths.length}
      onclick={actions.createGroup}>选中文件建组</button
    >
    <button
      disabled={busy ||
        filesLoading ||
        !!filesError ||
        !selectedPaths.length ||
        instanceCount < 2}
      onclick={actions.copy}>复制到实例</button
    >
  </div>
  <button
    disabled={busy || filesLoading || !!filesError || !selectedPaths.length}
    onclick={actions.enrich}>联网补充所选模组信息</button
  >
  <div class="filters">
    <label class="grow"
      >搜索<input
        bind:value={libraryBrowser.search}
        oninput={() => (libraryBrowser.page = 0)}
        placeholder="名称或模组 ID"
      />
    </label>
    <button
      disabled={!listReady}
      onclick={() =>
        (selectedPaths = [
          ...new Set([
            ...selectedPaths,
            ...pageFiles.map((f) => f.path),
          ]),
        ])}>选择当前页</button
    >
    <button onclick={() => (selectedPaths = [])}>清空选择</button>
    <span>已选 {selectedPaths.length}</span>
  </div>
  {#if filesLoading || !listReady}<p class="muted" role="status">
      {files.length ? "正在检查文件变化…" : "正在读取实例模组…"}
    </p>{/if}
  {#if filesError}<div class="banner error" role="alert">
      {filesError}。可点击刷新重试；已有列表仅供参考。
    </div>{/if}
  <div class="file-panel instance-files" aria-busy={filesLoading || !listReady || rendered < pageFiles.length}>
    {#each pageFiles.slice(0, rendered) as f (f.path)}
      <div class="file-row">
        <input
          type="checkbox"
          aria-label={`选择 ${f.name}`}
          checked={selectedPaths.includes(f.path)}
          onchange={() => togglePath(f.path)}
        />
        <ModFileInfo file={f} {tags} oninspect={f.mods.length && !busy && !filesLoading && !filesError ? () => actions.editConfig(f) : undefined} />
        <ModVersions file={f} />
        <span class="badge">{f.enabled ? "启用" : "禁用"}</span>
      </div>
    {/each}{#if listReady && !files.length && !filesLoading && !filesError}
      <p class="empty">实例中没有受管理的模组文件。</p>
    {/if}
  </div>
  {#if listReady}{@render pagination()}{/if}{/if}

{#snippet pagination()}
  <footer class="pagination">
    <button
      disabled={libraryBrowser.page === 0}
      onclick={() => libraryBrowser.page--}>上一页</button
    >
    <span>{libraryBrowser.page + 1} / {pageCount}</span>
    <button
      disabled={libraryBrowser.page + 1 >= pageCount}
      onclick={() => libraryBrowser.page++}>下一页</button
    >
  </footer>
{/snippet}
