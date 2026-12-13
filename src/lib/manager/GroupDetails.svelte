<script lang="ts">
  import { tr } from "../i18n";
  import type { Selection } from "../components/selection.svelte";
  import FileChoice from "../components/FileChoice.svelte";
  import { rearrange } from "../components/motion";
  import MinecraftVersionSelect from "./MinecraftVersionSelect.svelte";
  import Dropdown from "../components/Dropdown.svelte";
  import { groupLoaders, modSortOptions } from "./selectOptions";
  import ModFileInfo from "./ModFileInfo.svelte";
  import ModVersions from "./ModVersions.svelte";
  import { compareNames } from "./modInformation";
  import type { GroupEditor } from "./groupEditor.svelte";
  import { createLibraryBrowser } from "./libraryBrowser.svelte";
  import type { ModGroup } from "../generated/Library";
  let {
    editor,
    model,
    tags,
    currentGroup,
    busy,
    selection,
    onsave,
    oncopy,
    ondelete,
    onexport,
    onmembers,
    onrepair,
    onbulk,
    onapply,
  }: {
    editor: GroupEditor;
    model: Pick<
      ReturnType<typeof createLibraryBrowser>,
      "libraryFile" | "label" | "versions"
    >;
    tags: Record<string, string[]>;
    currentGroup: ModGroup | undefined;
    busy: boolean;
    selection: Selection;
    onsave: () => void;
    oncopy: () => void;
    ondelete: () => void;
    onexport: () => void;
    onmembers: () => void;
    onrepair: (id: string) => void;
    onbulk: (enabled: boolean, ids: string[]) => void;
    onapply: () => void;
  } = $props();
  const groupId = $derived(currentGroup?.id || "");
  const libraryFile = (id: string) => model.libraryFile(id),
    label = (f: Parameters<typeof model.label>[0]) => model.label(f),
    versions = (f: Parameters<typeof model.versions>[0]) => model.versions(f);
  const groupReady = (g: ModGroup) =>
    ["fabric", "forge", "neoForge"].includes(g.loader) &&
    !!g.minecraftVersion?.trim();
  const members = $derived.by(() => {
    const keyFor = editor.sort === "version" ? versions : label;
    return editor.draft.entries.map(entry => {
      const file = libraryFile(entry.fileId);
      return { entry, file, key: file ? keyFor(file) : entry.fileId };
    }).sort((a, b) => compareNames(a.key, b.key));
  });
  function bulk(enabled: boolean) {
    selection.start({
      label: enabled ? tr("groups.enableMods") : tr("groups.disableMods"),
      page: () => members.map(({ entry }) => entry.fileId),
      apply: ids => onbulk(enabled, ids),
    });
  }
</script>

<div class="editor-panel">
  <details class="instance-information" open={!editor.draft.id}>
    <summary>{tr("groups.modGroupDetails")}</summary>
    <div class="form-grid">
      <label>{tr("groups.groupName")}<input bind:value={editor.draft.name} /> </label>
      <Dropdown
        label={tr("common.loader")}
        bind:value={editor.draft.loader}
        options={groupLoaders}
      />
      <MinecraftVersionSelect bind:value={editor.draft.minecraftVersion} />
      <label>{tr("groups.notes")}<input bind:value={editor.draft.note} /> </label>
    </div>
  </details>
  <div class="toolbar">
    <button
      class="primary"
      disabled={busy ||
        !editor.draft.name.trim() ||
        (!editor.draft.id && !groupReady(editor.draft))}
      onclick={onsave}>{tr("groups.saveGroup")}</button
    >
    <button disabled={busy || !groupId} onclick={onapply}>{tr("common.applyGroup")}</button>
    <button disabled={busy || !currentGroup} onclick={oncopy}>{tr("common.copyGroup")}</button>
    <button disabled={busy || !currentGroup} onclick={onexport}
      >{tr("groups.exportModpack")}</button
    >
    <button disabled={busy || !currentGroup} onclick={ondelete}>{tr("common.deleteGroup")}</button>
    <button disabled={busy} onclick={onmembers}>{tr("groups.editMembers")}</button>
  </div>
  <div class="selection-bar">
    {#if !selection.operation}
      <button disabled={busy || !members.length} onclick={() => bulk(true)}>{tr("groups.enableMods")}</button>
      <button disabled={busy || !members.length} onclick={() => bulk(false)}>{tr("groups.disableMods")}</button>
    {/if}
    <span class="spacer"></span>
    <Dropdown
      label={tr("groups.sortBy")}
      inline
      bind:value={editor.sort}
      options={modSortOptions}
    />
  </div>
  <div class="group-files">
    {#each members as { entry: e, file: f } (e.fileId)}
      <div class="file-row" animate:rearrange>
        {#if selection.operation}
          <FileChoice {selection} id={e.fileId} name={f?.name || e.fileId} />
        {/if}
        {#if f}<ModFileInfo file={f} {tags} /><ModVersions
            file={f}
          />{:else}<span class="grow"
            ><strong>{tr("groups.missingReference")}</strong><small>{e.fileId}</small></span
          >{/if}
        <span class="badge">{e.enabled ? tr("common.enabled") : tr("common.disabled")}</span>
        {#if !f || f.missing}
          <span class="badge warning-text">{tr("common.missing")}</span>
          <button disabled={busy || !!selection.operation || !groupId} onclick={() => onrepair(e.fileId)}
            >{tr("common.repair")}</button
          >
        {/if}
      </div>
    {/each}{#if !editor.draft.entries.length}
      <p class="empty">{tr("groups.youCanSaveAnEmptyGroup")}</p>
    {/if}
  </div>
</div>
