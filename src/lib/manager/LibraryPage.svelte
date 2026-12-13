<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { tr, format } from "../i18n";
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
  <button class="primary" disabled={busy} onclick={onimport}>{tr("common.importMods")}</button>
  <button disabled={busy || !model.matching.length}
    onclick={() => choose(tr("library.removeMods"), ids => propose({ kind: "deleteFiles", ids }))}>{tr("library.removeMods")}</button>
  <button disabled={busy || !model.matching.length}
    onclick={() => choose(tr("common.replaceFile"), ids => onreplace(ids[0]), true)}>{tr("common.replaceFile")}</button>
  <button disabled={busy || !model.matching.length}
    onclick={() => choose(tr("common.fetchModInfo"), files =>
      startOnline({ kind: "enrich", instanceId: null, files, refresh: true }))}>{tr("common.fetchModInfo")}</button>
  <span class="spacer"> </span>
  <Dropdown
    label={tr("common.view")}
    inline
    bind:value={model.view}
    onchange={() => (model.page = 0)}
    options={[
      { value: "identity", label: tr("library.groupByID") },
      { value: "files", label: tr("library.allFiles") },
    ]}
  />
</div>
<div class="filters">
  <label class="grow"
    >{tr("common.search")}<input
      aria-label={tr("common.searchMods")}
      placeholder={tr("library.nameModIDOrTag")}
      bind:value={model.search}
      oninput={() => (model.page = 0)}
    />
  </label>
  <MinecraftVersionSelect
    label={tr("common.mcVersion")}
    placeholder={tr("library.allVersions")}
    compact
    bind:value={model.mcFilter}
    onchange={() => (model.page = 0)}
  />
  <Dropdown
    label={tr("common.loader")}
    bind:value={model.loaderFilter}
    onchange={() => (model.page = 0)}
    options={filterLoaders}
  />
  <Dropdown
    label={tr("library.status")}
    bind:value={model.statusFilter}
    onchange={() => (model.page = 0)}
    options={[
      { value: "", label: tr("common.all") },
      { value: "ok", label: tr("library.identified") },
      { value: "unknown", label: tr("library.unknownID") },
      { value: "missing", label: tr("common.missing") },
    ]}
  />
  <Dropdown label={tr("common.sortBy")} bind:value={model.sort} options={modSortOptions} />
</div>
{#if model.mcFilterError || (model.mcFilter && model.mcMatchedVersion !== model.mcFilter)}
  <div class="selection-bar">
    {#if model.mcFilterError}<span role="status"
        >{tr("library.mcFilterFailed", { reason: model.mcFilterError })}</span
      >
    {:else if model.mcFilter && model.mcMatchedVersion !== model.mcFilter}<span
        role="status">{tr("library.filteringByMCVersion")}</span
      >{/if}
  </div>
{/if}
<div class="workspace" class:with-detail={model.detail !== null}>
  <section class="file-panel" aria-label={tr("library.libraryFiles")}>
    {#if !model.matching.length}
      <div class="empty">
        <h2>{tr("library.noMatchingMods")}</h2>
        <p>{tr("library.tryDifferentFiltersOrImportA")}</p>
      </div>
    {/if}
    {#if model.view === "identity"}
      {#each model.pageIdentities as key (key)}
        <div class="identity-group">
          <div class="identity-title">
            {#if selection.operation && !selection.operation.single}
              {@const files = model.identityFiles(key)}
              {@const checked = files.filter(f => selection.selected.has(f.id)).length}
              <input type="checkbox" aria-label={tr("library.selectAllFilesFor", { name: key })}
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
              <span>{tr("library.files", { count: model.identityFiles(key).length })}</span>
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
          >{tr("library.closeDetails")}</button
        >
        <h2>{label(model.detail)}</h2>
        <p class="mono">{model.detail.name}</p>
        <dl>
          <dt>{tr("library.modID")}</dt>
          <dd>{ids(model.detail.mods).join(" / ") || tr("common.unknown")}</dd>
          <dt>{tr("library.version")}</dt>
          <dd>{versions(model.detail)}</dd>
          <dt>{tr("common.mcVersion")}</dt>
          <dd>{mc(model.detail)}</dd>
          <dt>{tr("common.loader")}</dt>
          <dd>{loaderText(model.detail)}</dd>
          <dt>{tr("library.sha256")}</dt>
          <dd class="mono">{model.detail.sha256}</dd>
        </dl>
        <p>{tr("library.directDependencies", { dependencies: format().list.format(dependencyNames(model.detail)) || tr("library.noneDeclared") })}</p>
        <p>
          {tr("library.directlyBundledMods", { mods: format().list.format(model.detail.mods
            .filter((m) => m.nestedPath && !m.nestedPath.includes("!/"))
            .map((m) => m.name)) || tr("library.noneDeclared") })}
        </p>
        <p>{displayed(model.detail).description || tr("library.noDescription")}</p>
        {#if model.detail.issues.length}
          <p class="warning-text">{model.detail.issues.map(line => uiText(line)).join(" · ")}</p>
        {/if}{#each ids(model.detail.mods) as id}
          <div class="tag-editor">
            <label
              >{tr("library.tagsFor", { name: id })}<input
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
                })}>{tr("library.saveTags")}</button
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
      <span class="badge warning-text">{tr("common.missing")}</span>
    {:else if !ids(f.mods).length}
      <span class="badge">{tr("library.noInformation")}</span>
    {/if}
  </div>
{/snippet}
