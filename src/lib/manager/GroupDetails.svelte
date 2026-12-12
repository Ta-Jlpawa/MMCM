<script lang="ts">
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
      label: enabled ? "批量启用" : "批量禁用",
      page: () => members.map(({ entry }) => entry.fileId),
      apply: ids => onbulk(enabled, ids),
    });
  }
</script>

<div class="editor-panel">
  <details class="instance-information" open={!editor.draft.id}>
    <summary>Mod 组信息</summary>
    <div class="form-grid">
      <label>组名称<input bind:value={editor.draft.name} /> </label>
      <Dropdown
        label="加载器"
        bind:value={editor.draft.loader}
        options={groupLoaders}
      />
      <MinecraftVersionSelect bind:value={editor.draft.minecraftVersion} />
      <label>备注<input bind:value={editor.draft.note} /> </label>
    </div>
  </details>
  <div class="toolbar">
    <button
      class="primary"
      disabled={busy ||
        !editor.draft.name.trim() ||
        (!editor.draft.id && !groupReady(editor.draft))}
      onclick={onsave}>保存组</button
    >
    <button disabled={busy || !groupId} onclick={onapply}>应用组</button>
    <button disabled={busy || !currentGroup} onclick={oncopy}>复制组</button>
    <button disabled={busy || !currentGroup} onclick={onexport}
      >导出为整合包</button
    >
    <button disabled={busy || !currentGroup} onclick={ondelete}>删除组</button>
    <button disabled={busy} onclick={onmembers}>修改组内模组</button>
  </div>
  <div class="selection-bar">
    {#if !selection.operation}
      <button disabled={busy || !members.length} onclick={() => bulk(true)}>批量启用</button>
      <button disabled={busy || !members.length} onclick={() => bulk(false)}>批量禁用</button>
    {/if}
    <span class="spacer"></span>
    <Dropdown
      label="组内排序"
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
            ><strong>引用不存在</strong><small>{e.fileId}</small></span
          >{/if}
        <span class="badge">{e.enabled ? "启用" : "禁用"}</span>
        {#if !f || f.missing}
          <span class="badge warning-text">失效</span>
          <button disabled={busy || !!selection.operation || !groupId} onclick={() => onrepair(e.fileId)}
            >修复</button
          >
        {/if}
      </div>
    {/each}{#if !editor.draft.entries.length}
      <p class="empty">空组可以保存。空组完整切换会移除实例内的受管理模组。</p>
    {/if}
  </div>
</div>
