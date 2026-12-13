<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { tr } from "../i18n";
  import { onMount, onDestroy } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { listen } from "@tauri-apps/api/event";
  import ConfigForm from "./ConfigForm.svelte";
  import { compareNames } from "./modInformation";
  import { editorCommand, indentText, textareaEdit, type Listing, type Candidate, type DocumentText, type Form, type DiffLine } from "./configEditing";
  import Modal from "../components/Modal.svelte";
  import Dropdown from "../components/Dropdown.svelte";
  import { tooltip } from "../components/tooltip";
  import type { InstanceFile } from "../generated/Library";
  let { instance, file, initialMod, onclose }: {
    instance: string; file: InstanceFile; initialMod: string; onclose: () => Promise<void>;
  } = $props();
  let modId = $state("");
  const modOptions = $derived([...new Map(file.mods.map(mod => [mod.id, {value:mod.id, label:mod.name+" · "+mod.id}])).values()]);
  const modName = $derived(file.mods.find(mod => mod.id === modId)?.name ?? file.name);
  let collapsed = $state(false);
  let backButton: HTMLButtonElement;
  let listing = $state<Listing | null>(null), selected = $state<Candidate | null>(null), doc = $state<DocumentText | null>(null);
  let model = $state<Form | null>(null), mode = $state<"visual" | "text" | "diff">("visual"), formSource = $state("");
  let draft = $state(""), error = $state(""), invalid = $state(""), syntax = $state(""), busy = $state(true), pending = $state(false);
  let search = $state(""), limit = $state(80), diffLimit = $state(120);
  let allFiles = $state.raw<Candidate[] | null>(null);
  const browse = $derived(allFiles !== null);
  let lines = $state<DiffLine[]>([]), diffCount = $state(0), comparing = $state(false);
  let disk = $state<DocumentText | null>(null), conflict = $state(false);
  let next = $state<null | (() => void | Promise<void>)>(null), alive = true, rev = $state(0), closing = false;
  const session = () => listing!.session;
  const dirty = $derived(!!doc && (draft !== doc.text || !!invalid));
  const bom = $derived(doc?.text.startsWith("\uFEFF") ? "\uFEFF" : "");
  const isAssociated = (entry: Candidate) => entry.matched || entry.linked;
  const filename = (entry: Candidate) => entry.path.slice(entry.path.lastIndexOf("/") + 1);
  const candidates = $derived.by(() => {
    const files = allFiles ?? listing?.files.filter(isAssociated) ?? [];
    const query = search.toLowerCase();
    return query ? files.filter(entry => entry.path.toLowerCase().includes(query)) : files;
  });
  const message = (e: unknown) => e instanceof Error ? e.message : typeof e === "object" && e && "message" in e ? String(e.message) : String(e);
  const args = () => ({ session: session(), document: selected!.id });
  async function inspect(text: string) { return editorCommand<Form>("preview", { ...args(), text }); }
  async function loadFile(file: Candidate) {
      busy = true;
      error = "";
      try {
          const value = await editorCommand<DocumentText>("open", { session: session(), document: file.id });
          const preview = value.format === "text" ? null : await editorCommand<Form>("preview", { session: session(), document: file.id, text: value.text });
          selected = file;
          doc = value;
          draft = value.text;
          formSource = draft;
          invalid = "";
          disk = null;
          conflict = false;
          diffLimit = 120;
          model = preview;
          syntax = preview?.error ?? "";
          mode = preview && !preview.error ? "visual" : "text";
          rev++;
      }
      catch (e) {
          error = message(e);
      }
      finally {
          busy = false;
      }
  }
  function setBrowse(enabled: boolean) {
    limit = 80;
    // 只在进入全部配置时排序，右键操作后保留当前行的位置。
    allFiles = enabled && listing
      ? [...listing.files].sort((a, b) => {
          const pinned = Number(isAssociated(b)) - Number(isAssociated(a));
          if (pinned || isAssociated(a)) return pinned;
          return compareNames(filename(a), filename(b)) || compareNames(a.path, b.path);
        })
      : null;
  }
  async function toggleLinked(file: Candidate) {
      if (!browse || file.matched || busy || closing || pending) return;
      busy = true;
      try {
          await editorCommand("associate", { session: session(), document: file.id, linked: !file.linked });
          file.linked = !file.linked;
      }
      catch (e) {
          error = message(e);
      }
      finally {
          busy = false;
      }
  }
  async function visual() {
      if (mode === "visual" || !selected || !doc || doc.format === "text" || busy)
          return;
      busy = true;
      try {
          const preview = await inspect(draft);
          model = preview;
          syntax = preview.error ?? "";
          if (preview.error) mode = "text";
          if (!preview.error) {
              formSource = draft;
              mode = "visual";
              rev++;
              error = "";
          }
      }
      catch (e) {
          error = message(e);
      }
      finally {
          busy = false;
      }
  }
  $effect(() => {
      if (mode !== "text" || !doc || doc.format === "text" || !selected)
          return;
      const text = draft, request = args();
      let stale = false;
      const timer = setTimeout(async () => {
          try {
              const issue = await editorCommand<string | null>("validate", { ...request, text });
              if (!stale)
                  syntax = issue ?? "";
          }
          catch (e) {
              if (!stale)
                  error = message(e);
          }
      }, 300);
      return () => { stale = true; clearTimeout(timer); };
  });
  $effect(() => {
      if (mode !== "diff" || !doc)
          return;
      const before = doc.text, after = draft, limit = diffLimit;
      comparing = true;
      let worker: Worker | undefined;
      const timer = setTimeout(() => {
          worker = new Worker(new URL("./configDiff.worker.ts", import.meta.url), { type: "module" });
          worker.onmessage = (e) => { lines = e.data.lines; diffCount = e.data.count; comparing = false; };
          worker.onerror = () => { error = tr("configEditor.couldNotCompareFilesReopenThe"); comparing = false; };
          worker.postMessage({ before, after, limit });
      }, 120);
      return () => { clearTimeout(timer); worker?.terminate(); };
  });
  async function save(): Promise<boolean> {
      if (!listing || !doc || !selected || invalid || busy || closing || conflict)
          return false;
      busy = true;
      error = "";
      try {
          const saved = await editorCommand<DocumentText>("save", { ...args(), text: draft, stamp: doc.stamp });
          doc = saved;
          draft = saved.text;
          invalid = "";
          disk = null;
          conflict = false;
          if (mode === "visual") {
              formSource = draft;
              model = await inspect(draft);
              rev++;
          }
          return true;
      }
      catch (e) {
          error = message(e);
          const code = (e as {
              code?: string;
          })?.code;
          if (code === "configConflict" || code?.toLowerCase().includes("changed"))
              conflict = true;
          return false;
      }
      finally {
          busy = false;
      }
  }
  function guard(action: () => void | Promise<void>) {
    if (busy || pending || closing) return;
    if (!dirty) { void action(); return; }
    next = action;
    pending = true;
  }
  export function requestExit(after?: () => void | Promise<void>) {
    guard(() => close(false, after));
  }
  async function resolve(choice: "save" | "discard" | "stay") {
      if (choice === "save" && !(await save())) {
          pending = false;
          next = null;
          return;
      }
      const action = next;
      pending = false;
      next = null;
      if (choice !== "stay")
          await action?.();
  }
  async function close(exit = false, after?: () => void | Promise<void>) {
      if (closing)
          return;
      closing = true;
      try {
          if (listing)
              await editorCommand("close", { session: session() });
          listing = null;
          await onclose();
          await after?.();
          if (exit)
              await getCurrentWindow().close();
      }
      catch (e) {
          error = message(e);
      }
      finally {
          closing = false;
      }
  }
  async function readDisk() { busy = true; try {
      disk = await editorCommand<DocumentText>("open", args());
  }
  catch (e) {
      error = message(e);
  }
  finally {
      busy = false;
  } }
  function rebase() {
      if (!disk)
          return;
      const prefix = disk.text.startsWith("\uFEFF") ? "\uFEFF" : "";
      draft = prefix + draft.replace(/^\uFEFF/, "");
      doc = disk;
      disk = null;
      conflict = false;
      error = "";
      mode = "diff";
      diffLimit = 120;
  }
  function keys(e: KeyboardEvent) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
          e.preventDefault();
          if (dirty && !pending && !closing)
              void save();
      }
  }
  async function begin(id:string) {
    busy = true;
    try {
      if (listing) await editorCommand("close",{session:session()});
      modId = id;
      listing = null; selected = null; doc = null; model = null;
      draft = ""; invalid = ""; error = ""; syntax = ""; search = "";
      allFiles = null; conflict = false; disk = null; limit = 80;
      const data = await editorCommand<Listing>("begin",{instance,modId:id,fileHash:file.sha256});
      if (!alive) { await editorCommand("close",{session:data.session}); return; }
      listing = data;
      const found = listing.files.filter(isAssociated);
      if (found.length === 1) await loadFile(found[0]);
    } catch(e) { error = message(e); }
    finally { busy = false; }
  }
  onMount(() => {
    backButton.focus({preventScroll:true});
    let off: (()=>void) | undefined;
    void (async () => {
      try {
        const unlisten=await listen("config-editor-close",()=>guard(()=>close(true)));
        if(!alive){unlisten();return;}
        off=unlisten;
        await begin(initialMod);
      } catch(e) { error = message(e); busy=false; }
    })();
    return ()=>{alive=false;off?.();};
  });
  onDestroy(() => { if (listing)
      void editorCommand("close", { session: session() }).catch(() => { }); });
</script>
<svelte:window onkeydown={keys}/>
<div class="editor" class:collapsed>
  <aside class="files" aria-label={tr("configEditor.configurationFiles")}>
    <div class="file-tools">
      <button class="icon" bind:this={backButton} aria-label={tr("configEditor.backToInstance")} use:tooltip={tr("configEditor.backToInstance")} onclick={()=>requestExit()}>
        <svg viewBox="0 0 20 20" aria-hidden="true"><path d="m11 4-6 6 6 6M5 10h12"/></svg>
      </button>
      {#if !collapsed}<strong use:tooltip={modName}>{modName}</strong>{/if}
      <button class="icon" aria-label={collapsed?tr("configEditor.expandFileSidebar"):tr("configEditor.collapseFileSidebar")} aria-expanded={!collapsed}
        use:tooltip={collapsed?tr("configEditor.expandFileSidebar"):tr("configEditor.collapseFileSidebar")} onclick={()=>collapsed=!collapsed}>
        <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M2.5 3.5h15v13h-15zM7.5 4v12"/></svg>
      </button>
    </div>
    {#if !collapsed}
      <div class="file-filters">
        {#if modOptions.length>1}
          <Dropdown label={tr("configEditor.mod")} options={modOptions} disabled={busy} bind:value={()=>modId,(id)=>{if(id!==modId)guard(()=>begin(id));}}/>
        {/if}
        <input class="search" type="search" placeholder={tr("configEditor.searchConfigurationFiles")} aria-label={tr("configEditor.searchConfigurationFiles")} bind:value={search} oninput={()=>limit=80}/>
        <label><input type="checkbox" checked={browse} onchange={e=>setBrowse(e.currentTarget.checked)}/>{tr("configEditor.browseAllFiles")}</label>
      </div>
      <div class="file-list">
        {#each candidates.slice(0,limit) as entry (entry.id)}
          <button class="file-entry" class:current={selected?.id===entry.id} class:linked={browse && isAssociated(entry)}
            aria-current={selected?.id===entry.id?"true":undefined} aria-label={entry.matched ? tr("configEditor.linkedAutomatically", { path: entry.path }) : entry.linked ? tr("configEditor.linked", { path: entry.path }) : entry.path}
            use:tooltip={entry.path} data-tooltip-area disabled={busy}
            onclick={()=>{if(selected?.id!==entry.id)guard(()=>loadFile(entry));}}
            oncontextmenu={e=>{e.preventDefault();void toggleLinked(entry);}}
            onkeydown={e=>{if(e.key==="ContextMenu"||(e.shiftKey&&e.key==="F10")){e.preventDefault();void toggleLinked(entry);}}}>
            {filename(entry)}
          </button>
        {/each}
        {#if candidates.length>limit}<button onclick={()=>limit+=80}>{tr("configEditor.showMoreFiles")}</button>{/if}
        {#if !busy&&!candidates.length}<p class="muted">{search?tr("configEditor.noMatchingFiles"):browse?tr("configEditor.noConfigurationFilesFound"):tr("configEditor.noMatchesTryBrowsingAllFiles")}</p>{/if}
      </div>
    {/if}
    <footer>
      <button class="primary save" disabled={busy||!dirty||!!invalid||conflict} aria-label={tr("common.save")} use:tooltip={tr("configEditor.saveCtrlS")} onclick={save}>
        <svg viewBox="0 0 20 20" aria-hidden="true"><path d="M3 3h11l3 3v11H3zM6 3v5h7V3M6 17v-6h8v6"/></svg>
        {#if !collapsed}{tr("common.save")}{/if}
      </button>
    </footer>
  </aside>
  <div class="editor-right">
    <nav class="modes" aria-label={tr("configEditor.editorMode")}>
      {#if !doc || doc.format!=="text"}
        <button disabled={!doc||busy} aria-pressed={mode==="visual"} onclick={visual}>{tr("configEditor.visual")}</button>
      {/if}
      <button disabled={!doc||busy||!!invalid} aria-pressed={mode==="text"} onclick={()=>mode="text"}>{tr("configEditor.text")}</button>
      <button disabled={!doc||busy||!!invalid} aria-pressed={mode==="diff"} onclick={()=>{mode="diff";diffLimit=120;}}>{tr("configEditor.lineDiff")}</button>
    </nav>
    {#if selected}<div class="document-name"><span class="path" use:tooltip={selected.path}>{selected.path}</span>{#if dirty}<span aria-label={tr("configEditor.unsaved")}>●</span>{/if}</div>{/if}
    <article>
      {#if listing?.shared}<p class="notice">{tr("configEditor.nonIsolatedInstancesShareThisConfiguration")}</p>{/if}
      {#if selected?.path.startsWith("defaultconfigs/")}<p class="notice">{tr("configEditor.defaultTemplateForNewWorlds")}</p>{/if}
      {#if error}<p class="notice" role="alert">{uiText(error)}</p>{/if}
      {#if conflict}<div class="notice"><button disabled={busy} onclick={readDisk}>{tr("configEditor.viewDiskVersion")}</button>
        {#if disk}<pre>{disk.text}</pre><button onclick={rebase}>{tr("configEditor.keepMyDraftAndUseThis")}</button><button onclick={()=>guard(()=>loadFile(selected!))}>{tr("configEditor.reloadFromDisk")}</button>{/if}</div>{/if}
      {#if invalid}<p role="alert">{invalid}</p>{/if}
      {#if doc&&selected}
        {#if mode==="diff"}
          <section class="diff" aria-label={tr("configEditor.lineDiff")}>
            {#if comparing}<p>{tr("configEditor.comparing")}</p>{:else if !diffCount}<p>{tr("configEditor.noTextDifferences")}</p>{:else}
              {#each lines as row}<div class="diff-row" class:added={row.op==="+"}><span>{row.line}</span><b>{row.op}</b><code>{row.text.replace(/\r\n$|\n$|\r$/,"")}<small>{row.text.endsWith("\r\n")?" CRLF":row.text.endsWith("\n")?" LF":row.text.endsWith("\r")?" CR":tr("configEditor.noNewline")}</small></code></div>{/each}
              {#if diffCount>diffLimit}<button onclick={()=>diffLimit+=120}>{tr("configEditor.showMoreChanges")}</button>{/if}
            {/if}
          </section>
        {:else if mode==="visual"&&model}
          <fieldset disabled={busy}>{#key rev}<ConfigForm source={formSource} {model} format={doc.format} onedit={(text,issue)=>{invalid=issue;if(text!==null)draft=text;}}/>{/key}</fieldset>
        {:else}
          {#if syntax}<p class="notice">{uiText(syntax)}</p>{/if}
          <textarea class="source" aria-label={tr("configEditor.configurationText")} spellcheck="false" disabled={busy}
            value={draft.slice(bom.length).replace(/\r\n?/g,"\n")}
            onkeydown={indentText}
            oninput={(e)=>draft=bom+textareaEdit(draft.slice(bom.length),e.currentTarget.value)}></textarea>
        {/if}
      {:else}<p class="empty">{busy?tr("configEditor.readingConfiguration"):tr("configEditor.selectAConfigurationFile")}</p>{/if}
    </article>
  </div>
</div>
<Modal bind:open={pending} title={tr("configEditor.saveUnsavedChanges")} {busy}>
  <div class="decision"><button class="primary" disabled={busy||!!invalid||conflict} onclick={()=>resolve("save")}>{tr("configEditor.saveAndContinue")}</button>
    <button disabled={busy} onclick={()=>resolve("discard")}>{tr("configEditor.discardChanges")}</button><button disabled={busy} onclick={()=>resolve("stay")}>{tr("configEditor.keepEditing")}</button></div>
</Modal>
<style>
  .editor {display:grid;grid-template-columns:clamp(170px,20%,265px) minmax(0,1fr);height:100%;min-height:0;background:var(--surface);color:var(--ink)}
  .editor.collapsed {grid-template-columns:44px minmax(0,1fr)}
  .files,.editor-right,article {display:flex;flex-direction:column;min-width:0;min-height:0}
  .files {background:var(--soft);border-right:1px solid var(--line)}
  .file-tools,.modes {display:flex;align-items:stretch;flex:none;height:41px;border-bottom:1px solid var(--line)}
  .file-tools {align-items:center;gap:4px;padding:0 5px}
  .file-tools strong,.path,.file-entry {overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .file-tools strong {flex:1;font-size:13px}
  .icon,.modes button {background:transparent;border:0;border-radius:0;box-shadow:none}
  .icon {padding:5px;display:grid;place-items:center;width:30px;height:30px}
  svg {width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:1.5;stroke-linecap:round;stroke-linejoin:round}
  .collapsed .file-tools {height:auto;flex-direction:column;padding:5px 0}
  .file-filters {display:grid;gap:9px;margin:0;padding:12px 10px;border-bottom:1px solid var(--line)}
  .search {width:100%;min-width:0;border-radius:2px}
  .file-filters label {display:flex;flex-direction:row;align-items:center;gap:6px;color:var(--muted);font-size:12px}
  .file-list {flex:1;min-height:0;overflow:auto;padding:5px}
  .file-entry {display:block;width:100%;height:32px;padding:0 8px;text-align:left;border:1px solid transparent;border-radius:0;background:transparent;box-shadow:none}
  .file-entry.current,.modes button[aria-pressed=true] {background:var(--accent-subtle);color:var(--accent);font-weight:600}
  .file-entry.linked {border-color:var(--action-positive)}
  .file-list p,.empty,.diff p {color:var(--muted);margin:12px}
  footer {margin-top:auto;padding:10px;border-top:1px solid var(--line)}
  .save {display:flex;align-items:center;justify-content:center;gap:7px;width:100%;border-radius:2px}
  .collapsed footer {padding:5px}.collapsed .save {padding:6px}
  .modes button {flex:1;min-width:0;padding:0 5px;border-right:1px solid var(--line);border-bottom:2px solid transparent}
  .modes button:last-child {border-right:0}.modes button[aria-pressed=true] {border-bottom-color:var(--accent)}
  .document-name {display:flex;align-items:center;gap:8px;color:var(--muted);font-size:12px;padding:7px 14px;border-bottom:1px solid var(--line)}
  .document-name span:last-child:not(.path){color:var(--accent);font-size:10px}
  article {flex:1;overflow:auto;overscroll-behavior:contain}
  article>fieldset {min-width:0;margin:0;border:0;padding:6px 16px 20px}
  .notice {background:var(--warn-bg);color:var(--warn);padding:8px 12px;margin:0;overflow-wrap:anywhere}
  .notice pre,.diff-row code {white-space:pre-wrap;overflow-wrap:anywhere}
  .source {flex:1 0 8em;width:100%;resize:none;padding:12px 14px;border:0;border-radius:0;background:var(--surface);color:var(--ink);font:13px/1.65 Consolas,monospace;white-space:pre;tab-size:4}
  .diff-row {display:grid;grid-template-columns:5ch 2ch minmax(0,1fr);gap:4px;padding:3px 10px;background:var(--danger-bg);font:13px/1.5 Consolas,monospace}
  .diff-row.added {background:var(--action-positive-bg)}
  .diff-row span,.diff-row small {color:var(--muted)} .diff-row span{text-align:right}
  .decision {display:flex;justify-content:flex-end;gap:8px;flex-wrap:wrap}
</style>
