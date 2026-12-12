<script lang="ts">
  import type { Selection } from "../components/selection.svelte";
  import FileChoice from "../components/FileChoice.svelte";
  import { expand, reveal } from "../components/motion";
  import Dropdown from "../components/Dropdown.svelte";
  import { filterLoaders, modSortOptions } from "./selectOptions";
  import type { Snippet } from "svelte";
  import type { LibraryIntent, LibraryFile } from "../generated/Library";
  import type { OnlineRequest } from "../generated/Online";
  import { tooltip } from "../components/tooltip";
  import ModFileInfo from "./ModFileInfo.svelte";
  import ModVersions from "./ModVersions.svelte";
  import MinecraftVersionSelect from "./MinecraftVersionSelect.svelte";
  import { createLibraryBrowser } from "./libraryBrowser.svelte";
  let {
    busy,
    selection,
    model,
    tags,
    propose,
    startOnline,
    pagination,
    onimport,
    onreplace,
  }: {
    busy: boolean;
    selection: Selection;
    model: ReturnType<typeof createLibraryBrowser>;
    tags: Record<string, string[]>;
    propose: (intent: LibraryIntent) => Promise<void>;
    startOnline: (request: OnlineRequest) => Promise<void>;
    pagination: Snippet;
    onimport: () => void;
    onreplace: (id: string) => void;
  } = $props();
  const ids = (mods: Parameters<typeof model.ids>[0]) => model.ids(mods);
  const label = (f: LibraryFile) => model.label(f),
    versions = (f: LibraryFile) => model.versions(f),
    mc = (f: LibraryFile) => model.mc(f),
    loaderText = (f: LibraryFile) => model.loaderText(f),
    identities = (f: LibraryFile) => model.identities(f),
    displayed = (f: LibraryFile) => model.displayed(f),
    dependencyNames = (f: LibraryFile) => model.dependencyNames(f);
  function choose(label: string, apply: (ids: string[]) => void, single = false) {
    model.detail = null;
    selection.start({ label, page: currentPage, apply, single });
  }
  function currentPage() {
    return model.view === "identity"
      ? model.pageIdentities.flatMap(key => model.identityFiles(key).map(f => f.id))
      : model.pageFiles.map(f => f.id);
  }
</script>

<div class="toolbar library-actions">
  <button class="primary" disabled={busy} onclick={onimport}>导入模组</button>
  <button disabled={busy || !model.matching.length}
    onclick={() => choose("移除模组", ids => propose({ kind: "deleteFiles", ids }))}>移除模组</button>
  <button disabled={busy || !model.matching.length}
    onclick={() => choose("替换库内文件", ids => onreplace(ids[0]), true)}>替换库内文件</button>
  <button disabled={busy || !model.matching.length}
    onclick={() => choose("联网补充信息", files =>
      startOnline({ kind: "enrich", instanceId: null, files, refresh: true }))}>联网补充信息</button>
  <span class="spacer"> </span>
  <Dropdown
    label="视图"
    inline
    bind:value={model.view}
    onchange={() => (model.page = 0)}
    options={[
      { value: "identity", label: "按身份聚合" },
      { value: "files", label: "全部文件" },
    ]}
  />
</div>
<div class="filters">
  <label class="grow"
    >搜索<input
      aria-label="搜索模组"
      placeholder="名称、模组 ID 或标签"
      bind:value={model.search}
      oninput={() => (model.page = 0)}
    />
  </label>
  <MinecraftVersionSelect
    label="MC 版本"
    placeholder="全部 MC 版本"
    compact
    bind:value={model.mcFilter}
    onchange={() => (model.page = 0)}
  />
  <Dropdown
    label="加载器"
    bind:value={model.loaderFilter}
    onchange={() => (model.page = 0)}
    options={filterLoaders}
  />
  <Dropdown
    label="状态"
    bind:value={model.statusFilter}
    onchange={() => (model.page = 0)}
    options={[
      { value: "", label: "全部" },
      { value: "ok", label: "已识别" },
      { value: "unknown", label: "身份未知" },
      { value: "missing", label: "失效" },
    ]}
  />
  <Dropdown label="排序" bind:value={model.sort} options={modSortOptions} />
</div>
{#if model.mcFilterError || (model.mcFilter && model.mcMatchedVersion !== model.mcFilter)}
  <div class="selection-bar">
    {#if model.mcFilterError}<span role="status"
        >MC 筛选失败：{model.mcFilterError}</span
      >
    {:else if model.mcFilter && model.mcMatchedVersion !== model.mcFilter}<span
        role="status">正在按 MC 版本筛选…</span
      >{/if}
  </div>
{/if}
<div class="workspace" class:with-detail={model.detail !== null}>
  <section class="file-panel" aria-label="库文件清单">
    {#if !model.matching.length}
      <div class="empty">
        <h2>没有匹配的模组</h2>
        <p>可以调整筛选条件或导入本地 JAR。</p>
      </div>
    {/if}
    {#if model.view === "identity"}
      {#each model.pageIdentities as key (key)}
        <div class="identity-group">
          <div class="identity-title">
            {#if selection.operation && !selection.operation.single}
              {@const files = model.identityFiles(key)}
              {@const checked = files.filter(f => selection.selected.has(f.id)).length}
              <input type="checkbox" aria-label={`选择 ${key} 的全部文件`}
                checked={checked === files.length} indeterminate={checked > 0 && checked < files.length}
                onchange={() => selection.toggleGroup(files.map(f => f.id))} />
            {/if}
            <button
              class="identity-heading"
              aria-expanded={model.expanded.includes(key)}
              onclick={() =>
                (model.expanded = model.expanded.includes(key)
                  ? model.expanded.filter((v) => v !== key)
                  : [...model.expanded, key])}
            >
              <span>{model.expanded.includes(key) ? "−" : "+"} {key}</span>
              <span>{model.identityFiles(key).length} 个文件</span>
            </button>
          </div>
          {#if model.expanded.includes(key)}
            <div class="identity-files" transition:expand>
              {#each model.identityFiles(key) as f (f.id)}{@render libraryRow(f)}{/each}
            </div>
          {/if}
        </div>
      {/each}
    {:else}{#each model.pageFiles as f}{@render libraryRow(f)}{/each}{/if}
  </section>
  {#if model.detail}
    <div class="library-detail-space">
      <aside class="detail-panel" transition:reveal={{ x: 9, y: 0 }}>
        <button class="text-button" onclick={() => (model.detail = null)}
          >关闭详情</button
        >
        <h2>{label(model.detail)}</h2>
        <p class="mono">{model.detail.name}</p>
        <dl>
          <dt>模组 ID</dt>
          <dd>{ids(model.detail.mods).join(" / ") || "未知"}</dd>
          <dt>版本</dt>
          <dd>{versions(model.detail)}</dd>
          <dt>MC 版本</dt>
          <dd>{mc(model.detail)}</dd>
          <dt>加载器</dt>
          <dd>{loaderText(model.detail)}</dd>
          <dt>内容 SHA-256</dt>
          <dd class="mono">{model.detail.sha256}</dd>
        </dl>
        <p>直接依赖：{dependencyNames(model.detail).join("、") || "无声明"}</p>
        <p>
          直接嵌套模组：{model.detail.mods
            .filter((m) => m.nestedPath && !m.nestedPath.includes("!/"))
            .map((m) => m.name)
            .join("、") || "无声明"}
        </p>
        <p>{displayed(model.detail).description || "无描述"}</p>
        {#if model.detail.issues.length}
          <p class="warning-text">{model.detail.issues.join(" · ")}</p>
        {/if}{#each ids(model.detail.mods) as id}
          <div class="tag-editor">
            <label
              >{id} 的标签<input
                value={(tags[id] || []).join(", ")}
                oninput={(e) => (model.tagDraft[id] = e.currentTarget.value)}
              />
            </label>
            <button
              disabled={busy}
              onclick={() =>
                propose({
                  kind: "tags",
                  modId: id,
                  tags: (model.tagDraft[id] ?? (tags[id] || []).join(", ")).split(
                    /[,，]/,
                  ),
                })}>保存标签</button
            >
          </div>
        {/each}
      </aside>
    </div>
  {/if}
</div>
{@render pagination()}

{#snippet libraryRow(f: LibraryFile)}
  <div class="file-row" class:missing={f.missing}>
    {#if selection.operation}
      <FileChoice {selection} id={f.id} name={f.name} />
    {/if}
    <ModFileInfo
      file={f}
      {tags}
      oninspect={() => {
        selection.cancel(false);
        model.detail = f;
        model.tagDraft = Object.fromEntries(
          ids(f.mods).map((id) => [id, (tags[id] || []).join(", ")]),
        );
      }}
    />
    <ModVersions file={f} />

    {#if f.missing}
      <span class="badge warning-text">失效</span>
    {:else if !ids(f.mods).length}
      <span class="badge">信息未知</span>
    {/if}
  </div>
{/snippet}
