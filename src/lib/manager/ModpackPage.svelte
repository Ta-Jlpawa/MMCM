<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { format as localeFormat, tr } from "../i18n";
  import { tooltip } from "../components/tooltip";
  import Dropdown from "../components/Dropdown.svelte";
  import { groupLoaders } from "./selectOptions";
  import { onDestroy, onMount } from "svelte";
  import Modal from "../components/Modal.svelte";
  import MinecraftVersionSelect from "./MinecraftVersionSelect.svelte";
  import PackExportStatus from "./PackExportStatus.svelte";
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
  let outputPrompt = $state(false),
    keyOpen = $state(false),
    issueOpen = $state(false),
    skipped = $state<string[]>([]),
    choosing = $state(false),
    cancelling = $state(false);
  let visit = 0;
  const plan = $derived(session.plan?.importing === (mode === "import") ? session.plan : null);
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
  const loaderNames = $derived({ fabric: "Fabric", forge: "Forge", neoForge: "NeoForge", unknown: tr("common.unknown"), vanilla: tr("common.vanilla") });
  const bytes = (n: number) =>
    n < 1024
      ? `${n} B`
      : n >= 1048576
      ? `${localeFormat().number.format(Math.round(n / 1048576 * 10) / 10)} MiB`
      : `${localeFormat().number.format(Math.ceil(n / 1024))} KiB`;
  $effect(() => {
    session.estimate();
  });
  // 轮询会替换整个快照，仅当任务或待处理问题变化时清空选择。
  const decisionKey = $derived(importQuestion?.kind === "files" && session.view
    ? JSON.stringify([session.view.id, session.view.revision]) : "");
  $effect.pre(() => {
    void decisionKey;
    skipped = [];
  });
  $effect(() => {
    issueOpen = active && !!(importQuestion || problem);
    if (!active) { keyOpen = false; outputPrompt = false; }
  });
  onMount(() => {
    if (initialGroup) {
      mode = "group";
      source = initialGroup;
      void inspectSource();
    }
  });
  onDestroy(() => {
    ++visit;
    if (session.inspecting) void session.clear().catch(console.error);
  });
  export function leave() {
    if (session.running) return false;
    ++visit;
    finish();
    return true;
  }
  function finish() {
    source = "";
    output = null;
    void session.clear().catch(console.error);
  }
  function switchMode(next: typeof mode) {
    if (locked || next === mode) return;
    finish();
    mode = next;
  }
  function form() {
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
    if (!active || mode === "import") return;
    if (!source) {
      await session.clear();
      return;
    }
    const inspected = await session.inspect(
      mode === "group"
        ? { kind: "group", groupId: source }
        : { kind: "instance", instanceId: source },
    );
    if (inspected && inspected === plan) form();
  }
  async function pickImport() {
    const current = visit;
    choosing = true;
    try {
      const file = await pickPackFile("import");
      if (file && current === visit && active && mode === "import") {
        const inspected = await session.inspect({ kind: "import", selection: file.handle });
        if (inspected && inspected === plan) form();
      }
    } catch (e) {
      if (current === visit) session.error = formatError(e);
    } finally {
      choosing = false;
    }
  }
  async function pickOutput() {
    if (!plan || plan.importing || locked) return false;
    const current = visit, id = plan.id, selectedFormat = format;
    choosing = true;
    session.error = "";
    try {
      const file = await pickPackFile("output", { format, name: title, version });
      if (!file || !active || current !== visit || id !== plan?.id || selectedFormat !== format) return false;
      output = file;
      return true;
    } catch (e) {
      if (current === visit && id === plan?.id) session.error = formatError(e);
      return false;
    } finally {
      choosing = false;
    }
  }
  async function chooseAndStart() {
    outputPrompt = false;
    if (await pickOutput()) await execute();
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
    if (!canStart || !active) return;
    if (mode !== "import" && !output) {
      outputPrompt = true;
      return;
    }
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
  const showingExport = $derived(plan && !plan.importing && (session.running || !!session.view));
  const modModes = $derived([
    { value: "preferReferences", label: tr("modpacks.preferLinksEmbedRemainingFiles") },
    { value: "embedded", label: tr("modpacks.embedAllFiles") },
    { value: "references", label: tr("modpacks.downloadLinksOnly") },
  ] as const);
  const choosingContents = $derived(mode !== "import" && !!plan && !session.running && !session.view);
  const exportReady = $derived(
    version.trim() && mc && ["fabric", "forge", "neoForge"].includes(loader) && loaderVersion.trim(),
  );
  const canStart = $derived(
    !!plan &&
      !plan.blockers.length &&
      !locked &&
      !session.view &&
      title.trim() &&
      (mode === "import"
        ? root && directoryId.trim()
        : exportReady),
  );
</script>

<section class="pack-page" class:export-layout={choosingContents}>
  {#if showingExport}
    <PackExportStatus
      {session} {title} {version} {format} {bytes} {deciding} {cancelling}
      minecraft={mc ?? ""} loader={loaderNames[loader]} {loaderVersion}
      modMode={modModes.find(item => item.value === modMode)?.label ?? ""}
      destination={output?.path ?? ""}
      oncancel={cancelOperation} onfinish={finish} onerror={() => (issueOpen = true)}
    />
  {:else}
  <div class="pack-modes" aria-label={tr("modpacks.modpackActions")}>
    {#each [["import", tr("modpacks.importModpack")], ["instance", tr("modpacks.exportInstance")], ["group", tr("modpacks.exportGroup")]] as [key, label]}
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
      <section class="pack-source" aria-label={tr("modpacks.modpackFile")}>
        <div>
          <h2>{plan?.metadata.name || tr("modpacks.chooseAModpack")}</h2>
          {#if plan?.sourceDirectory}
            <p class="path" title={plan.sourceDirectory}>{plan.sourceDirectory}</p>
          {:else}
            <p class="muted">{tr("modpacks.supportsMrpackAndZipWithModrinth")}</p>
          {/if}
        </div>
        <button class:primary={!plan} disabled={locked} onclick={pickImport}>
          {plan ? tr("modpacks.changeFile") : tr("modpacks.chooseModpack")}
        </button>
        {#if plan}
          <dl class="pack-metadata">
            <div><dt>{tr("modpacks.format")}</dt><dd>{plan.format === "modrinth" ? "Modrinth" : "CurseForge"}</dd></div>
            <div><dt>Minecraft</dt><dd>{plan.environment.minecraft}</dd></div>
            <div><dt>{tr("common.loader")}</dt><dd>{loaderNames[plan.environment.loader]} {plan.environment.loaderVersion}</dd></div>
          </dl>
        {/if}
      </section>
    {:else}
      <div class="export-origin" class:compact={choosingContents}>
        <Dropdown
          label={mode === "group" ? tr("modpacks.savedModGroup") : tr("modpacks.sourceInstance")}
          inline={choosingContents}
          bind:value={source}
          disabled={locked}
          searchable
          placeholder={tr("modpacks.chooseASource")}
          onchange={inspectSource}
          options={[
            { value: "", label: tr("modpacks.chooseASource") },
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
      </div>
    {/if}
    {#if session.inspecting}<p class="muted" role="status">{tr("progress.checkingSource")}</p>{/if}
    {#if session.error && !problem && !importQuestion}
      <p class="banner error" role="alert">{session.error}</p>
    {/if}
    {#if plan}
      {#if !session.running && !session.view}
        {#if mode === "import"}
          <div class="pack-fields import-fields">
            <h2 class="wide">{tr("modpacks.installLocation")}</h2>
            <label>{tr("modpacks.instanceName")}<input bind:value={title} maxlength="256" /></label>
            <label
              >{tr("modpacks.instanceFolderID")}<input
                bind:value={directoryId}
                maxlength="150"
              /></label
            >
            <div class="wide">
              <Dropdown
                label={tr("modpacks.isolatedGameRoot")}
                bind:value={root}
                searchable
                placeholder={tr("modpacks.chooseAnIsolatedRoot")}
                options={roots.map((r) => ({
                  value: r.id,
                  label: r.directory,
                }))}
              />
            </div>
            {#if !roots.length}<p class="wide warning">
                {tr("modpacks.firstAddAGameFolderWith")}
              </p>{/if}
            {#if selectedRoot && directoryId.trim()}
              <p class="destination wide"><span>{tr("modpacks.destination")}</span><span class="mono">{selectedRoot.directory.replace(/[\\/]$/, "")}\versions\{directoryId.trim()}</span></p>
            {/if}
          </div>
        {:else}
          <details class="export-settings">
            <summary>{tr("modpacks.exportSettings")}<span class:warning={!exportReady || !title.trim()}>
              {exportReady && title.trim() ? (format === "modrinth" ? "Modrinth" : "CurseForge") + " · " + mc + " · " + loaderNames[loader] + " " + loaderVersion : tr("modpacks.completeTheExportSettings")}
            </span></summary>
            <div class="pack-fields">
              <label>{tr("modpacks.modpackName")}<input bind:value={title} maxlength="256" /></label>
              <label>{tr("modpacks.packVersion")}<input bind:value={version} /></label>
              <Dropdown
                label={tr("modpacks.exportFormat")}
                bind:value={format}
                onchange={() => (output = null)}
                options={[
                  { value: "modrinth", label: "Modrinth (.mrpack)" },
                  { value: "curseforge", label: "CurseForge (.zip)" },
                ]}
              />
              <Dropdown
                label={tr("modpacks.modFiles")}
                bind:value={modMode}
                options={[...modModes]}
              />
              {#if plan.environment.minecraft}<label
                  >{tr("common.mcVersion")}<input disabled value={mc} /></label
                >{:else}<MinecraftVersionSelect bind:value={mc} />{/if}
              <Dropdown
                label={tr("common.loader")}
                bind:value={loader}
                disabled={plan.environment.loader !== "unknown"}
                options={groupLoaders}
              />
              <label
                >{tr("modpacks.exactLoaderVersion")}<input
                  bind:value={loaderVersion}
                  disabled={!!plan.environment.loaderVersion}
                  placeholder={tr("modpacks.enterTheVersionToExport")}
                /></label
              >
              <label>{tr("modpacks.author")}<input bind:value={author} /></label><label class="wide"
                >{tr("modpacks.description")}<input bind:value={summary} /></label
              >
            </div>
          </details>
        {/if}
        {#if plan.blockers.length}
          <div class="banner error" role="alert">
            {#each plan.blockers as blocker}<p>{uiText(blocker)}</p>{/each}
          </div>
        {/if}
        {#if mode === "import" && plan.warnings.length}
          <div class="banner">
            {#each plan.warnings as warning}<p>{uiText(warning)}</p>{/each}
          </div>
        {/if}
        {#if mode !== "import"}
          <div class="pack-tree">
            <header>
              <strong>{tr("modpacks.exportContents")}</strong
              >{#if session.parent}<button
                  onclick={() =>
                    session.browse(
                      session.parent.split("/").slice(0, -1).join("/"),
                    )}>{tr("modpacks.up")}</button
                >{/if}<span class="path" use:tooltip={session.parent}>{session.parent || tr("modpacks.root")}</span>
              {#if session.page.total > 40}<div class="toolbar tree-pages">
                  <button
                    disabled={session.offset === 0}
                    onclick={() =>
                      session.browse(session.parent, session.offset - 40)}
                    >{tr("common.previous")}</button
                  ><span
                    >{session.offset + 1}–{Math.min(
                      session.offset + 40,
                      session.page.total,
                    )} / {session.page.total}</span
                  ><button
                    disabled={session.offset + 40 >= session.page.total}
                    onclick={() =>
                      session.browse(session.parent, session.offset + 40)}
                    >{tr("common.next")}</button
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
                        indeterminate={entry.directory && !session.selected.includes(entry.id)
                          && !session.inherited(entry.id) && session.selected.some(id => id.startsWith(entry.id + "/"))}
                        checked={entry.required ||
                          session.selected.includes(entry.id) ||
                          session.inherited(entry.id)}
                        onchange={() => session.toggle(entry.id)}
                      /> <span>{entry.path === "servers.dat" ? tr("modpacks.serversFile")
                        : entry.path === "options.txt" ? tr("modpacks.optionsFile") : entry.path}
                        {#if entry.id.startsWith("fallback:")} · {tr("modpacks.otherFolder")}{/if}</span></label
                    >
                    {#if entry.directory}<button
                        onclick={() => session.browse(entry.id)}>{tr("modpacks.open")}</button
                      >{:else}<small
                        >{entry.required
                          ? tr("modpacks.required")
                          : !entry.enabled
                            ? tr("common.disabled")
                            : bytes(entry.bytes)}</small
                      >{/if}
                  </div>
                {:else}<p class="muted">{tr("modpacks.noFilesHere")}</p>{/each}
              </div>
            {/key}
          </div>
        {/if}
      {/if}
    {/if}
    {#if session.view}
      <section class="pack-status" aria-label={tr("modpacks.modpackProgress")}>
        <div class="status-heading">
          <h2 aria-live="polite">{uiText(session.view.phase, session.view.ui)}</h2>
          {#if session.view.totalFiles}
            <span class="muted">{tr("modpacks.processedOfFiles", { done: session.view.completedFiles, total: session.view.totalFiles })}</span>
          {/if}
        </div>
        {#if download}
          {#if download.activeFiles.length}
            <div class="download-files">
              <span>{tr("modpacks.downloading")}</span>
              <ul aria-label={tr("modpacks.activeDownloads")}>
                {#each download.activeFiles.slice(0, 5) as file (file)}
                  <li class="mono" title={file}>{file}</li>
                {/each}
              </ul>
              {#if download.activeFiles.length > 5}
                <small>{tr("modpacks.andMore", { count: download.activeFiles.length - 5 })}</small>
              {/if}
            </div>
          {/if}
          {#if download.totalBytes !== null && download.totalBytes > 0}
            <progress max={download.totalBytes} value={download.doneBytes} aria-label={tr("common.totalDownloadProgress")}></progress>
            <small>{tr("modpacks.downloaded", { done: bytes(download.doneBytes), total: bytes(download.totalBytes) })}</small>
          {:else}
            <progress aria-label={tr("modpacks.downloading")}></progress>
            <small>{tr("modpacks.downloadedCheckingTotalSize", { done: bytes(download.doneBytes) })}</small>
          {/if}
        {:else}
        {#if session.view.currentFile}
          <p class="current-file"><span>{tr("modpacks.currentFile")}</span><span class="mono">{session.view.currentFile}</span></p>
        {/if}
        {#if session.view.totalBytes}
          <progress max={session.view.totalBytes} value={session.view.doneBytes} aria-label={tr("common.currentStep")}></progress>
          <small>{bytes(session.view.doneBytes)} / {bytes(session.view.totalBytes)}</small>
        {:else if session.running && !question && session.view.state !== "cancelling"}
          <progress aria-label={tr("common.processing")}></progress>
        {/if}
        {/if}
        {#if session.running && !question}
          <div class="status-actions">
            <button disabled={committing || cancelling || session.view.state === "cancelling"} onclick={cancelOperation}>
              {cancelling ? tr("modpacks.cancelling") : tr("common.cancelOperation")}
            </button>
          </div>
        {/if}
      </section>
      {#if !session.running}
        <div class="pack-result">
          {#if session.view.outcome}
            <p class="path">{session.view.outcome.output || tr("modpacks.instanceAddedToTheList")}</p>
            {#each session.view.outcome.warnings as msg}<p class="warning">{uiText(msg)}</p>{/each}
            {#each session.view.outcome.skippedMods as m}<p>{m.name} · {uiText(m.reason)}</p>{/each}
          {/if}
          {#each session.view.outcome?.residuals ?? [] as path}
            <p class="warning path">{tr("modpacks.retainedFiles", { path: path })}</p>
          {/each}
          <div class="toolbar">
            {#if problem}<button onclick={() => (issueOpen = true)}>{tr("modpacks.viewError")}</button>{/if}
            <button onclick={finish}>{tr("modpacks.finish")}</button>
          </div>
        </div>
      {/if}
    {/if}
  </div>
  {#if plan && !session.running && !session.view}
    <footer class="pack-actions">
      {#if mode !== "import"}
        <div class="output-file">
          <button onclick={pickOutput} disabled={choosing}>{tr("modpacks.chooseOutput")}</button>
          {#if output}<span class="path" use:tooltip={output.path}>{output.path}</span>{/if}
        </div>
      {/if}
      <p class="muted">{tr(mode === "import" ? "modpacks.importSummary" : "modpacks.exportSummary", { count: session.estimateValue.files, size: bytes(session.estimateValue.bytes) })}</p>
      <button class="primary" disabled={!canStart} onclick={execute}>
        {mode === "import" ? tr("common.import") : tr("modpacks.startExport")}
      </button>
    </footer>
  {/if}
  {/if}
</section>

<Modal bind:open={outputPrompt} title={tr("modpacks.outputFile")} windowTitlebar={packWindowBar}>
  <p>{tr("modpacks.missingOutput")}</p>
  <div class="dialog-actions">
    <button onclick={() => (outputPrompt = false)}>{tr("common.exit")}</button>
    <button class="primary" onclick={chooseAndStart}>{tr("modpacks.chooseOutput")}</button>
  </div>
</Modal>

<Modal
  bind:open={issueOpen}
  windowTitlebar={packWindowBar}
  dismissible={!importQuestion}
  title={importQuestion?.kind === "environment" ? tr("modpacks.environmentSetupIssue")
    : importQuestion?.kind === "java" ? tr("modpacks.prepareJava", { version: importQuestion.offer.major })
    : importQuestion?.kind === "files" ? tr("modpacks.resolveMissingFiles")
    : mode === "import" ? tr("modpacks.modpackImportFailed") : tr("modpacks.modpackExportFailed")}
>
  {#if importQuestion?.kind === "environment"}
    <p class="banner warning environment-issue" role="alert">{uiText(importQuestion.issue.message, importQuestion.issue.ui)}</p>
    {#if importQuestion.repairable}<p>{tr("modpacks.repairVerifiesTheReplacementAndBacks")}</p>{/if}
    <p>{tr("modpacks.skippingOmitsTheAffectedFilesOr")}</p>
    <div class="dialog-actions pack-dialog-actions">
      <button disabled={deciding} onclick={cancelOperation}>{tr("modpacks.cancelImport")}</button>
      <button disabled={deciding} onclick={() => session.respond({ kind: "retry" })}>{tr("modpacks.retry")}</button>
      {#if importQuestion.repairable}
        <button class="primary" disabled={deciding} onclick={() => session.respond({ kind: "repairEnvironment" })}>{tr("common.repair")}</button>
      {/if}
      <button class:primary={!importQuestion.repairable} disabled={deciding} onclick={() => session.respond({ kind: "skipEnvironment" })}>{tr("modpacks.skipAndContinue")}</button>
    </div>
  {:else if importQuestion?.kind === "java"}
    <p>{importQuestion.offer.release} · {bytes(importQuestion.offer.bytes)}</p>
    <p class="path">{importQuestion.offer.source}<br />{importQuestion.offer.destination}</p>
    <div class="dialog-actions pack-dialog-actions">
      <button disabled={deciding} onclick={cancelOperation}>{tr("modpacks.cancelImport")}</button>
      <button disabled={deciding} onclick={() => session.respond({ kind: "skipJava" })}>{tr("modpacks.skipJava")}</button>
      <button disabled={deciding} onclick={localJava}>{tr("modpacks.chooseLocalJava")}</button>
      <button class="primary" disabled={deciding} onclick={() => session.respond({ kind: "downloadJava" })}>{tr("modpacks.allowDownload")}</button>
    </div>
  {:else if importQuestion?.kind === "files"}
    {@const missingNames = new Map(importQuestion.missing.map((item) => [item.id, item.name]))}
    {#if importQuestion.missing.length}
      <p>{tr("modpacks.selectModsToSkipMissingRequired")}</p>
    {/if}
    <div class="pack-issues">
      {#each importQuestion.errors as issue}
        <p class="banner warning" role="alert">{uiText(issue.message, issue.ui)}</p>
      {/each}
      {#each importQuestion.missing as missing (missing.id)}
        <label class="pack-issue-option">
          <input type="checkbox" checked={skipped.includes(missing.id)} disabled={deciding}
            onchange={event => {
              skipped = event.currentTarget.checked
                ? [...skipped, missing.id] : skipped.filter(id => id !== missing.id);
            }} />
          <span><strong>{missing.name}{missing.required ? tr("modpacks.requiredLabel") : ""}</strong><small>{uiText(missing.reason)}</small></span>
        </label>
      {/each}
      {#each importQuestion.replaceableIds as id (id)}
        {@const name = missingNames.get(id) || id}
        <button disabled={deciding} onclick={() => replacement(id)}>{tr("modpacks.chooseLocalFileFor", { name: name })}</button>
      {/each}
    </div>
    <div class="dialog-actions pack-dialog-actions">
      <button disabled={deciding} onclick={cancelOperation}>{mode === "import" ? tr("modpacks.cancelImport") : tr("modpacks.cancelExport")}</button>
      {#if importQuestion.errors.some((issue) => ["missingApiKey", "invalidApiKey", "credentialUnreadable", "forbidden", "sourceDisabled"].includes(issue.code)) ||
        importQuestion.missing.some((file) => ["sourceDisabled", "sourcesUnavailable"].includes(file.reasonCode))}
        <button disabled={deciding} onclick={() => (keyOpen = true)}>{tr("common.modPlatforms")}</button>
      {/if}
      <button disabled={deciding} onclick={() => session.respond({ kind: "retry" })}>{tr("modpacks.retry")}</button>
      {#if importQuestion.missing.length}
        <button class="primary" disabled={deciding || !skipped.length} onclick={() => session.respond({
          kind: "files",
          skipIds: [...skipped],
          replacements: {},
        })}>{tr("modpacks.skipSelectedMods")}</button>
      {/if}
    </div>
  {:else if problem}
    <p class="banner error" role="alert">{problem}</p>
    <div class="dialog-actions"><button class="primary" onclick={() => (issueOpen = false)}>{tr("common.ok")}</button></div>
  {/if}
  {#if importQuestion && session.error}<p class="banner error" role="alert">{session.error}</p>{/if}
</Modal>
<Modal bind:open={keyOpen} title={tr("common.modPlatforms")} windowTitlebar={packWindowBar}><PlatformSettings /></Modal>

{#snippet packWindowBar()}<TitleBar section={tr("navigation.modpacks")} />{/snippet}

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
  .pack-status,
  .pack-result,
  .import-fields {
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    background: var(--surface);
    padding: 12px 16px;
  }
  .export-origin { min-width: 0; }
  .export-origin.compact :global(.dropdown) { display: flex; align-items: center; width: 100%; }
  .export-origin.compact :global(.dropdown-trigger) { flex: 1; min-width: 0; }
  .pack-tree header .path {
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
  .export-settings .pack-fields {
    padding: 12px 0 4px;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 205px), 1fr));
  }
  .export-settings input:disabled,
  .export-settings :global(.dropdown-trigger:disabled) {
    color: var(--muted);
    -webkit-text-fill-color: currentColor;
    background: var(--hover);
    border-color: var(--line);
    opacity: 1;
    cursor: not-allowed;
    user-select: none;
  }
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
