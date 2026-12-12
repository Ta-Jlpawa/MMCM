<script lang="ts">
  import { tooltip } from "../components/tooltip";
  import Dropdown from "../components/Dropdown.svelte";
  import { groupLoaders } from "./selectOptions";
  import { onMount } from "svelte";
  import Modal from "../components/Modal.svelte";
  import MinecraftVersionSelect from "./MinecraftVersionSelect.svelte";
  import PlatformSettings from "./PlatformSettings.svelte";
  import TitleBar from "./TitleBar.svelte";
  import { type ModpackSession, pickPackFile } from "./modpackSession.svelte";
  import { modpackImportSettings } from "./modpackSettings";
  import { formatError } from "./errors";
  import type { LibraryCatalog } from "../generated/Library";
  import type {
    PackFormat,
    PackModMode,
    PackSelection,
  } from "../generated/Modpack";
  let {
    catalog,
    initialGroup = "",
    session,
    active,
  }: {
    catalog: LibraryCatalog;
    initialGroup?: string;
    session: ModpackSession;
    active: boolean;
  } = $props();
  let mode = $state<"import" | "instance" | "group">("import"),
    source = $state(""),
    root = $state("");
  let format = $state<PackFormat>("modrinth"),
    modMode = $state<PackModMode>("preferReferences");
  let output = $state<PackSelection | null>(null),
    title = $state(""),
    directoryId = $state("");
  let version = $state("1.0"),
    author = $state(""),
    summary = $state("");
  let mc = $state<string | null>(null),
    loader = $state<"fabric" | "forge" | "neoForge" | "unknown" | "vanilla">(
      "unknown",
    ),
    loaderVersion = $state("");
  let keyOpen = $state(false),
    issueOpen = $state(false),
    skipped = $state<string[]>([]),
    choosing = $state(false),
    cancelling = $state(false);
  const roots = $derived(catalog.gameRoots.filter((r) => r.isolated));
  const selectedRoot = $derived(roots.find((entry) => entry.id === root));
  const locked = $derived(session.running || choosing || session.inspecting);
  const question = $derived(session.view?.question);
  const download = $derived(session.view?.download);
  const importQuestion = $derived(question?.kind === "export" ? null : question);
  const problem = $derived(
    session.view?.state === "failed" && session.view.error
      ? formatError(session.view.error)
      : mode === "import" && !locked
        ? session.error
        : "",
  );
  const deciding = $derived(session.responding || choosing || cancelling);
  const committing = $derived(session.view?.state === "committing");
  const loaderNames = { fabric: "Fabric", forge: "Forge", neoForge: "NeoForge", unknown: "未知", vanilla: "原版" };
  const bytes = (n: number) =>
    n < 1024
      ? `${n} B`
      : n >= 1048576
      ? `${(n / 1048576).toFixed(1)} MiB`
      : `${Math.ceil(n / 1024)} KiB`;
  $effect(() => {
    session.estimate();
  });
  $effect(() => {
    void session.view?.revision;
    skipped = [];
  });
  $effect(() => {
    issueOpen = active && !!(importQuestion || problem);
    if (!active) keyOpen = false;
  });
  onMount(() => {
    if (initialGroup) {
      mode = "group";
      source = initialGroup;
      void inspectSource();
    }
  });
  export async function leave() {
    if (committing) return false;
    try {
      await session.clear();
      return true;
    } catch (e) {
      session.error = formatError(e);
      return false;
    }
  }
  async function switchMode(next: typeof mode) {
    if (locked || next === mode) return;
    await session.clear();
    mode = next;
    source = "";
    output = null;
  }
  function form() {
    const plan = session.plan;
    if (!plan) return;
    title = plan.metadata.name;
    version = plan.metadata.version;
    author = plan.metadata.author;
    summary = plan.metadata.summary;
    mc = plan.environment.minecraft || null;
    loader = plan.environment.loader;
    loaderVersion = plan.environment.loaderVersion;
    directoryId = title.replace(/[<>:"/\\|?*]/g, "_").replace(/[. ]+$/, "");
    root = roots[0]?.id ?? "";
    output = null;
  }
  async function inspectSource() {
    if (!source) {
      await session.clear();
      return;
    }
    await session.inspect(
      mode === "group"
        ? { kind: "group", groupId: source }
        : { kind: "instance", instanceId: source },
    );
    form();
  }
  async function pickImport() {
    choosing = true;
    try {
      const file = await pickPackFile("import");
      if (file) {
        await session.inspect({ kind: "import", selection: file.handle });
        form();
      }
    } catch (e) {
      session.error = formatError(e);
    } finally {
      choosing = false;
    }
  }
  async function pickOutput() {
    choosing = true;
    try {
      const file = await pickPackFile("output", format);
      if (file) output = file;
    } catch (e) {
      session.error = formatError(e);
    } finally {
      choosing = false;
    }
  }
  async function replacement(id: string) {
    choosing = true;
    try {
      const file = await pickPackFile("replacement");
      if (file)
        await session.respond({
          kind: "files",
          skipIds: [],
          replacements: { [id]: file.handle },
        });
    } catch (e) {
      session.error = formatError(e);
    } finally {
      choosing = false;
    }
  }
  async function localJava() {
    choosing = true;
    try {
      const file = await pickPackFile("java");
      if (file)
        await session.respond({ kind: "useJava", selection: file.handle });
    } catch (e) {
      session.error = formatError(e);
    } finally {
      choosing = false;
    }
  }
  async function cancelOperation() {
    if (cancelling) return;
    cancelling = true;
    try {
      await session.cancel();
    } catch (e) {
      session.error = formatError(e);
    } finally {
      cancelling = false;
    }
  }
  async function execute() {
    if (!session.plan) return;
    if (mode === "import")
      await session.start({
        kind: "import",
        name: title,
        directoryId,
        rootId: root,
        optionalIds: [],
        javaSelection: null,
        settings: { ...$modpackImportSettings },
      });
    else if (output && mc)
      await session.start({
        kind: "export",
        outputSelection: output.handle,
        format,
        metadata: { name: title, version, author, summary },
        environment: { minecraft: mc, loader, loaderVersion },
        mode: modMode,
        selectedIds: session.selected,
        overwrite: output.exists,
      });
  }
  const choosingContents = $derived(mode !== "import" && !!session.plan && !session.running && !session.view);
  const exportReady = $derived(
    version.trim() && mc && ["fabric", "forge", "neoForge"].includes(loader) && loaderVersion.trim(),
  );
  const canStart = $derived(
    !!session.plan &&
      !session.plan.blockers.length &&
      !locked &&
      !session.view &&
      title.trim() &&
      (mode === "import"
        ? root && directoryId.trim()
        : output && exportReady),
  );
</script>

<section class="pack-page" class:export-layout={choosingContents}>
  <div class="pack-modes" aria-label="整合包操作">
    {#each [["import", "导入整合包"], ["instance", "从实例导出"], ["group", "从 Mod 组导出"]] as [key, label]}
      <button
        class:active={mode === key}
        aria-pressed={mode === key}
        disabled={locked}
        onclick={() => switchMode(key as typeof mode)}>{label}</button
      >
    {/each}
  </div>
  <div class="pack-body">
    {#if mode === "import"}
      <section class="pack-source" aria-label="整合包文件">
        <div>
          <h2>{session.plan?.metadata.name || "选择整合包"}</h2>
          {#if session.plan?.sourceDirectory}
            <p class="path" title={session.plan.sourceDirectory}>{session.plan.sourceDirectory}</p>
          {:else}
            <p class="muted">支持 .mrpack 和 .zip，按包内清单识别 Modrinth 或 CurseForge 格式</p>
          {/if}
        </div>
        <button class:primary={!session.plan} disabled={locked} onclick={pickImport}>
          {session.plan ? "更换文件…" : "选择整合包文件…"}
        </button>
        {#if session.plan}
          <dl class="pack-metadata">
            <div><dt>格式</dt><dd>{session.plan.format === "modrinth" ? "Modrinth" : "CurseForge"}</dd></div>
            <div><dt>Minecraft</dt><dd>{session.plan.environment.minecraft}</dd></div>
            <div><dt>加载器</dt><dd>{loaderNames[session.plan.environment.loader]} {session.plan.environment.loaderVersion}</dd></div>
          </dl>
        {/if}
      </section>
    {:else}
      <div class="export-origin" class:compact={choosingContents}>
        <Dropdown
          label={mode === "group" ? "已保存的 Mod 组" : "来源实例"}
          inline={choosingContents}
          bind:value={source}
          disabled={locked}
          searchable
          placeholder="请选择来源"
          onchange={inspectSource}
          options={[
            { value: "", label: "请选择来源" },
            ...(mode === "group"
              ? catalog.groups.map((g) => ({ value: g.id, label: g.name }))
              : catalog.instances.map((i) => ({
                  value: i.id,
                  label: catalog.instances.some(
                    (other) => other.id !== i.id && other.name === i.name,
                  )
                    ? `${i.name} (${i.directory})`
                    : i.name,
                  description: i.directory,
                }))),
          ]}
        />
        {#if session.plan?.sourceDirectory}
          <span class="path" use:tooltip={session.plan.sourceDirectory}>
            {session.plan.sharedDirectory ? "共用数据目录" : "来源"} · {session.plan.sourceDirectory}
          </span>
        {/if}
      </div>
    {/if}
    {#if session.inspecting}<p class="muted" role="status">正在检查来源…</p>{/if}
    {#if session.error && !problem && !importQuestion}
      <p class="banner error" role="alert">{session.error}</p>
    {/if}
    {#if session.plan}
      {#if !session.running && !session.view}
        {#if mode === "import"}
          <div class="pack-fields import-fields">
            <h2 class="wide">安装位置</h2>
            <label>实例名称<input bind:value={title} maxlength="256" /></label>
            <label
              >实例目录 ID<input
                bind:value={directoryId}
                maxlength="150"
              /></label
            >
            <div class="wide">
              <Dropdown
                label="隔离游戏根目录"
                bind:value={root}
                searchable
                placeholder="请选择隔离根目录"
                options={roots.map((r) => ({
                  value: r.id,
                  label: r.directory,
                }))}
              />
            </div>
            {#if !roots.length}<p class="wide warning">
                请先在游戏实例页面添加启用版本隔离的游戏目录。
              </p>{/if}
            {#if selectedRoot && directoryId.trim()}
              <p class="destination wide"><span>目标目录</span><span class="mono">{selectedRoot.directory.replace(/[\\/]$/, "")}\versions\{directoryId.trim()}</span></p>
            {/if}
          </div>
        {:else}
          <details class="export-settings">
            <summary>导出设置<span class:warning={!exportReady || !title.trim()}>
              {exportReady && title.trim() ? (format === "modrinth" ? "Modrinth" : "CurseForge") + " · " + mc + " · " + loaderNames[loader] + " " + loaderVersion : "请补全导出信息"}
            </span></summary>
            <div class="pack-fields">
              <label>整合包名称<input bind:value={title} maxlength="256" /></label>
              <label>包版本<input bind:value={version} /></label>
              <Dropdown
                label="导出格式"
                bind:value={format}
                onchange={() => (output = null)}
                options={[
                  { value: "modrinth", label: "Modrinth (.mrpack)" },
                  { value: "curseforge", label: "CurseForge (.zip)" },
                ]}
              />
              <Dropdown
                label="模组文件"
                bind:value={modMode}
                options={[
                  {
                    value: "preferReferences",
                    label: "优先下载信息，其余嵌入原文件",
                  },
                  { value: "embedded", label: "全部原文件" },
                  { value: "references", label: "仅下载信息" },
                ]}
              />
              {#if session.plan.environment.minecraft}<label
                  >MC 版本<input readonly value={mc} /></label
                >{:else}<MinecraftVersionSelect bind:value={mc} />{/if}
              <Dropdown
                label="加载器"
                bind:value={loader}
                disabled={session.plan.environment.loader !== "unknown"}
                options={groupLoaders}
              />
              <label
                >加载器精确版本<input
                  bind:value={loaderVersion}
                  readonly={!!session.plan.environment.loaderVersion}
                  placeholder="填写本次导出的版本"
                /></label
              >
              <label>作者<input bind:value={author} /></label><label class="wide"
                >说明<input bind:value={summary} /></label
              >
            </div>
          </details>
        {/if}
        {#if session.plan.blockers.length}
          <div class="banner error" role="alert">
            {#each session.plan.blockers as blocker}<p>{blocker}</p>{/each}
          </div>
        {/if}
        {#if mode === "import" && session.plan.warnings.length}
          <div class="banner">
            {#each session.plan.warnings as warning}<p>{warning}</p>{/each}
          </div>
        {/if}
        {#if mode !== "import"}
          <div class="pack-tree">
            <header>
              <strong>导出内容</strong
              >{#if session.parent}<button
                  onclick={() =>
                    session.browse(
                      session.parent.split("/").slice(0, -1).join("/"),
                    )}>上一级</button
                >{/if}<span class="path" use:tooltip={session.parent}>{session.parent || "根目录"}</span>
              {#if session.page.total > 40}<div class="toolbar tree-pages">
                  <button
                    disabled={session.offset === 0}
                    onclick={() =>
                      session.browse(session.parent, session.offset - 40)}
                    >上一页</button
                  ><span
                    >{session.offset + 1}–{Math.min(
                      session.offset + 40,
                      session.page.total,
                    )} / {session.page.total}</span
                  ><button
                    disabled={session.offset + 40 >= session.page.total}
                    onclick={() =>
                      session.browse(session.parent, session.offset + 40)}
                    >下一页</button
                  >
                </div>{/if}
            </header>
            {#key session.parent + ":" + session.offset}
              <div class="export-list">
                {#each session.page.entries as entry (entry.id)}
                  <div class="file-row">
                    <label
                      ><input
                        type="checkbox"
                        disabled={entry.required || session.inherited(entry.id)}
                        checked={entry.required ||
                          session.selected.includes(entry.id) ||
                          session.inherited(entry.id)}
                        onchange={() => session.toggle(entry.id)}
                      /> <span>{entry.path}</span></label
                    >
                    {#if entry.directory}<button
                        onclick={() => session.browse(entry.id)}>展开</button
                      >{:else}<small
                        >{entry.required
                          ? "必需"
                          : !entry.enabled
                            ? "禁用"
                            : bytes(entry.bytes)}</small
                      >{/if}
                  </div>
                {:else}<p class="muted">此处没有文件。</p>{/each}
              </div>
            {/key}
          </div>
        {/if}
      {/if}
    {/if}
    {#if session.view}
      <section class="pack-status" aria-label="整合包进度">
        <div class="status-heading">
          <h2 aria-live="polite">{session.view.phase}</h2>
          {#if session.view.totalFiles}
            <span class="muted">已处理 {session.view.completedFiles} / {session.view.totalFiles} 个文件</span>
          {/if}
        </div>
        {#if download}
          {#if download.activeFiles.length}
            <div class="download-files">
              <span>正在下载</span>
              <ul aria-label="正在下载的文件">
                {#each download.activeFiles.slice(0, 5) as file (file)}
                  <li class="mono" title={file}>{file}</li>
                {/each}
              </ul>
              {#if download.activeFiles.length > 5}
                <small>以及另外 {download.activeFiles.length - 5} 项...</small>
              {/if}
            </div>
          {/if}
          {#if download.totalBytes !== null && download.totalBytes > 0}
            <progress max={download.totalBytes} value={download.doneBytes} aria-label="总下载进度"></progress>
            <small>已下载 {bytes(download.doneBytes)} / {bytes(download.totalBytes)}</small>
          {:else}
            <progress aria-label="正在下载"></progress>
            <small>已下载 {bytes(download.doneBytes)} · 正在确认总大小</small>
          {/if}
        {:else}
        {#if session.view.currentFile}
          <p class="current-file"><span>当前文件</span><span class="mono">{session.view.currentFile}</span></p>
        {/if}
        {#if session.view.totalBytes}
          <progress max={session.view.totalBytes} value={session.view.doneBytes} aria-label="当前步骤进度"></progress>
          <small>{bytes(session.view.doneBytes)} / {bytes(session.view.totalBytes)}</small>
        {:else if session.running && !question && session.view.state !== "cancelling"}
          <progress aria-label="正在处理"></progress>
        {/if}
        {/if}
        {#if session.running && !question}
          <div class="status-actions">
            <button disabled={committing || cancelling || session.view.state === "cancelling"} onclick={cancelOperation}>
              {cancelling ? "正在取消…" : "取消操作"}
            </button>
          </div>
        {/if}
      </section>
      {#if question?.kind === "export"}<div class="decision">
          <h3>确认导出</h3>
          <p>{question.files} 个文件 · {bytes(question.bytes)}</p>
          <p class="path">{question.output}</p>
          {#if question.warnings.length}<details open>
              <summary>注意事项（{question.warnings.length}）</summary
              >{#each question.warnings as warning}<p class="warning">
                  {warning}
                </p>{/each}
            </details>{/if}<button
            class="primary"
            disabled={deciding}
            onclick={() => session.respond({ kind: "export" })}
            >{question.overwrite ? "确认替换并导出" : "确认导出"}</button
          >
          <div class="toolbar">
            <button disabled={deciding} onclick={cancelOperation}>取消操作</button>
          </div>
        </div>{/if}
      {#if !session.running}
        <div class="pack-result">
          {#if session.view.outcome}
            <p class="path">{session.view.outcome.output || "实例已加入游戏实例列表。"}</p>
            {#each session.view.outcome.warnings as msg}<p class="warning">{msg}</p>{/each}
            {#each session.view.outcome.skippedMods as m}<p>{m.name} · {m.reason}</p>{/each}
          {/if}
          {#each session.view.outcome?.residuals ?? [] as path}
            <p class="warning path">保留材料 · {path}</p>
          {/each}
          <div class="toolbar">
            {#if problem}<button onclick={() => (issueOpen = true)}>查看失败原因</button>{/if}
            <button onclick={async () => {
              await session.clear();
              source = "";
              output = null;
            }}>结束本次操作</button>
          </div>
        </div>
      {/if}
    {/if}
  </div>
  {#if session.plan && !session.running && !session.view}
    <footer class="pack-actions">
      {#if mode !== "import"}
        <div class="output-file">
          <button onclick={pickOutput} disabled={choosing}>选择输出文件…</button>
          {#if output}<span class="path" use:tooltip={output.path}>{output.path}</span>{/if}
        </div>
      {/if}
      <p class="muted">{mode === "import" ? "将导入" : "已选"} <strong>{session.estimateValue.files}</strong> 个文件 · 已知大小 {bytes(session.estimateValue.bytes)}</p>
      <button class="primary" disabled={!canStart} onclick={execute}>
        {mode === "import" ? "确认导入" : "检查导出内容"}
      </button>
    </footer>
  {/if}
</section>

<Modal
  bind:open={issueOpen}
  windowTitlebar={packWindowBar}
  dismissible={!importQuestion}
  title={importQuestion?.kind === "environment" ? "环境安装遇到问题"
    : importQuestion?.kind === "java" ? `准备 Java ${importQuestion.offer.major}`
    : importQuestion?.kind === "files" ? "处理未取得的文件"
    : mode === "import" ? "整合包导入失败" : "整合包导出失败"}
>
  {#if importQuestion?.kind === "environment"}
    <p class="banner warning environment-issue" role="alert">{importQuestion.issue.message}</p>
    {#if importQuestion.repairable}<p>修复会校验替换文件并备份原件。此文件由同一游戏目录下的实例共用，修复会立即生效。</p>{/if}
    <p>忽略后将跳过受影响的环境文件或步骤，其他环境、模组和配置会继续安装。请按实例中的环境安装说明补装缺失部分。</p>
    <div class="dialog-actions pack-dialog-actions">
      <button disabled={deciding} onclick={cancelOperation}>取消导入</button>
      <button disabled={deciding} onclick={() => session.respond({ kind: "retry" })}>重试</button>
      {#if importQuestion.repairable}
        <button class="primary" disabled={deciding} onclick={() => session.respond({ kind: "repairEnvironment" })}>修复</button>
      {/if}
      <button class:primary={!importQuestion.repairable} disabled={deciding} onclick={() => session.respond({ kind: "skipEnvironment" })}>忽略并继续导入</button>
    </div>
  {:else if importQuestion?.kind === "java"}
    <p>{importQuestion.offer.release} · {bytes(importQuestion.offer.bytes)}</p>
    <p class="path">{importQuestion.offer.source}<br />{importQuestion.offer.destination}</p>
    <div class="dialog-actions pack-dialog-actions">
      <button disabled={deciding} onclick={cancelOperation}>取消导入</button>
      <button disabled={deciding} onclick={() => session.respond({ kind: "skipJava" })}>跳过 Java</button>
      <button disabled={deciding} onclick={localJava}>选择本机 Java…</button>
      <button class="primary" disabled={deciding} onclick={() => session.respond({ kind: "downloadJava" })}>同意下载</button>
    </div>
  {:else if importQuestion?.kind === "files"}
    {@const missingNames = new Map(importQuestion.missing.map((item) => [item.id, item.name]))}
    {#if importQuestion.missing.length}
      <p>勾选要忽略的模组。跳过必需模组可能导致游戏无法启动，实例中会保存缺失模组清单。</p>
    {/if}
    <div class="pack-issues">
      {#each importQuestion.errors as issue}
        <p class="banner warning" role="alert">{issue.message}</p>
      {/each}
      {#each importQuestion.missing as missing (missing.id)}
        <label class="pack-issue-option">
          <input type="checkbox" value={missing.id} bind:group={skipped} disabled={deciding} />
          <span><strong>{missing.name}{missing.required ? "（必需）" : ""}</strong><small>{missing.reason}</small></span>
        </label>
      {/each}
      {#each importQuestion.replaceableIds as id (id)}
        {@const name = missingNames.get(id) || id}
        <button disabled={deciding} onclick={() => replacement(id)}>为 {name} 选择本地文件…</button>
      {/each}
    </div>
    <div class="dialog-actions pack-dialog-actions">
      <button disabled={deciding} onclick={cancelOperation}>{mode === "import" ? "取消导入" : "取消导出"}</button>
      {#if importQuestion.errors.some((issue) => ["missingApiKey", "invalidApiKey", "credentialUnreadable", "forbidden", "sourceDisabled"].includes(issue.code)) ||
        importQuestion.missing.some((file) => ["sourceDisabled", "sourcesUnavailable"].includes(file.reasonCode))}
        <button disabled={deciding} onclick={() => (keyOpen = true)}>模组平台设置</button>
      {/if}
      <button disabled={deciding} onclick={() => session.respond({ kind: "retry" })}>重试</button>
      {#if importQuestion.missing.length}
        <button class="primary" disabled={deciding || !skipped.length} onclick={() => session.respond({
          kind: "files",
          skipIds: skipped,
          replacements: {},
        })}>忽略所选模组</button>
      {/if}
    </div>
  {:else if problem}
    <p class="banner error" role="alert">{problem}</p>
    <div class="dialog-actions"><button class="primary" onclick={() => (issueOpen = false)}>知道了</button></div>
  {/if}
  {#if importQuestion && session.error}<p class="banner error" role="alert">{session.error}</p>{/if}
</Modal>
<Modal bind:open={keyOpen} title="模组平台设置" windowTitlebar={packWindowBar}><PlatformSettings /></Modal>

{#snippet packWindowBar()}<TitleBar section="整合包" />{/snippet}

<style>
  .pack-page {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
    flex: 1;
    width: min(100%, 980px);
  }
  .pack-modes,
  .pack-tree header {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    flex-wrap: wrap;
  }
  .pack-modes button.active {
    background: var(--accent-subtle);
    border-color: var(--accent-line);
    font-weight: 600;
  }
  .pack-body {
    display: grid;
    align-content: start;
    gap: 12px;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    padding: 2px 4px 6px 2px;
    scroll-padding: 4px;
  }
  .pack-source {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 12px;
    border: 1px solid var(--accent-line);
    border-radius: var(--radius-panel);
    padding: 14px 16px;
    background: linear-gradient(115deg, var(--accent-subtle), var(--surface) 72%);
  }
  .pack-source h2 {
    overflow-wrap: anywhere;
  }
  .pack-source .path {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pack-metadata {
    grid-column: 1 / -1;
    display: flex;
    gap: 8px 20px;
    flex-wrap: wrap;
    border-top: 1px solid var(--line);
    padding-top: 10px;
    margin: 0;
  }
  .pack-metadata dt {
    color: var(--muted);
    font-size: 12px;
  }
  .pack-metadata dd {
    margin: 2px 0 0;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .pack-fields label {
    display: grid;
    gap: 0.25rem;
    min-width: 0;
  }
  .pack-fields {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 180px), 1fr));
    gap: 10px 12px;
  }
  .import-fields {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .destination,
  .current-file {
    display: grid;
    gap: 2px;
    min-width: 0;
    padding: 8px 10px;
    background: var(--soft);
    border-radius: var(--radius-control);
    overflow-wrap: anywhere;
  }
  .destination span:first-child,
  .current-file span:first-child {
    color: var(--muted);
    font-size: 12px;
  }
  .wide {
    grid-column: 1/-1;
  }
  .path {
    overflow-wrap: anywhere;
    color: var(--muted);
    margin: 0.1rem 0;
  }
  .pack-tree,
  .decision,
  .pack-status,
  .pack-result,
  .import-fields {
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    background: var(--surface);
    padding: 12px 16px;
  }
  .export-origin { min-width: 0; }
  .export-origin.compact {
    display: grid;
    grid-template-columns: minmax(0, min(50%, 400px)) minmax(0, 1fr);
    align-items: center;
    gap: 14px;
  }
  .export-origin.compact :global(.dropdown-trigger) { flex: 1; }
  .export-origin.compact:has(> :only-child) { grid-template-columns: minmax(0, 1fr); }
  .export-origin .path, .pack-tree header .path {
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .export-layout {
    width: 100%;
    min-width: 0;
  }
  .export-layout .pack-body {
    display: flex;
    flex-direction: column;
    flex: 1;
    gap: 10px;
  }
  .export-layout .pack-body > :global(*) {
    flex-shrink: 0;
  }
  .export-settings {
    border-block: 1px solid var(--line);
    padding: 9px 0;
  }
  .export-settings summary {
    cursor: pointer;
    font-weight: 600;
  }
  .export-settings summary span {
    margin-left: 12px;
    font-weight: 400;
    color: var(--muted);
    overflow-wrap: anywhere;
  }
  .export-settings summary .warning { color: var(--warn); }
  .export-settings .pack-fields { padding: 12px 0 4px; }
  .pack-tree {
    display: flex;
    flex-direction: column;
    min-height: 175px;
    flex: 1 0 175px;
    padding: 0;
    overflow: hidden;
  }
  .pack-tree header {
    flex: none;
    padding: 8px 12px;
    background: var(--soft);
    border-bottom: 1px solid var(--line);
  }
  .pack-tree header .path { flex: 1; }
  .tree-pages { margin-left: auto; font-variant-numeric: tabular-nums; }
  .export-list {
    min-height: 0;
    flex: 1 1 0;
    overflow: auto;
    scrollbar-width: thin;
  }
  .output-file {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1 1 140px;
  }
  .output-file button, .file-row button, .file-row small { flex: none; }
  .output-file .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pack-actions p { margin: 0; }
  .file-row {
    display: flex;
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    min-height: 37px;
    padding: 5px 12px;
    font-size: 13px;
  }
  .file-row label {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: 0.45rem;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .file-row input[type="checkbox"] {
    flex: 0 0 auto;
    width: auto;
  }
  .file-row button,
  .pack-tree header button {
    min-height: 26px;
    padding: 2px 8px;
  }
  .file-row small,
  .muted,
  .pack-status small {
    color: var(--muted);
  }
  p.warning:not(.banner) {
    color: var(--warning);
  }
  .pack-status,
  .pack-result {
    display: grid;
    gap: 10px;
  }
  .status-heading,
  .pack-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }
  .status-actions {
    justify-self: end;
  }
  .pack-status progress {
    width: 100%;
    height: 8px;
    accent-color: var(--accent);
  }
  .download-files {
    display: grid;
    min-width: 0;
    gap: 5px;
  }
  .download-files ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .download-files li {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pack-actions {
    border-top: 1px solid var(--line);
    padding: 8px 4px 2px;
  }
  .pack-actions strong {
    color: var(--ink);
  }
  .environment-issue {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .pack-dialog-actions {
    flex-wrap: wrap;
  }
  .pack-issues {
    display: grid;
    gap: 8px;
    min-height: 0;
    max-height: min(32dvh, 240px);
    overflow: auto;
    padding: 2px 4px;
  }
  .pack-issues button {
    justify-self: start;
    max-width: 100%;
    overflow-wrap: anywhere;
  }
  .pack-issue-option {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: center;
    gap: 10px;
    background: var(--soft);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    padding: 8px 10px;
    color: var(--ink);
    font-size: 14px;
    overflow-wrap: anywhere;
  }
  .pack-issue-option small {
    display: block;
  }
</style>
