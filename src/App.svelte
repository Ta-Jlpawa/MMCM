<script lang="ts">
  import Dropdown from "./lib/components/Dropdown.svelte";
  import { tooltip } from "./lib/components/tooltip";
  import { onMount, onDestroy } from "svelte";
  import ModOperations from "./lib/components/ModOperations.svelte";
  import Modal from "./lib/components/Modal.svelte";
  import VirtualModList from "./lib/components/VirtualModList.svelte";
  import type { ModAction } from "./lib/generated/ModOperations";
  import { desktop, readBootstrapInfo } from "./lib/desktop";
  import { loaderLabel, issueLabel, errorLabel } from "./lib/i18n/instances";
  import type { BootstrapInfo } from "./lib/generated/BootstrapInfo";
  import type { ConfigInspection } from "./lib/generated/Config";
  import type {
    InstanceRecord,
    LoaderKind,
    RuntimeSide,
    ModListFilter,
    ModArtifact,
    ConfigSummary,
    ScanTask,
    ScanReport,
  } from "./lib/generated/Instances";

  let info = $state<BootstrapInfo | null>(null);
  let records = $state<InstanceRecord[]>([]);
  let selectedId = $state("");
  let instance = $derived(records.find((item) => item.id === selectedId));
  let tab = $state<"mods" | "configs" | "report">("mods");
  let query = $state("");
  let search = $state("");
  let offset = $state(0);
  let total = $state(0);
  let configs = $state<ConfigSummary[]>([]);
  let artifact = $state<ModArtifact | null>(null);
  let inspection = $state<ConfigInspection | null>(null);
  let document = $state<ConfigSummary | null>(null);
  let report = $state<ScanReport | null>(null);
  let task = $state<ScanTask | null>(null);
  let loading = $state(false);
  let detailLoading = $state(false);
  let busy = $state(false);
  let operationBusy = $state(false);
  let error = $state("");
  let addVisible = $state(false);
  let path = $state("");
  let name = $state("");
  let editVisible = $state(false);
  let editName = $state("");
  let minecraft = $state("");
  let loader = $state<LoaderKind>("unknown");
  let loaderVersion = $state("");
  let side = $state<RuntimeSide>("unknown");
  let removeVisible = $state(false);
  let manageVisible = $state(false);
  let operationSession = $state(0);
  let modAction = $state<ModAction>("import");
  let enabledFilter = $state("all");
  let warningFilter = $state("all");
  let loaderFilter = $state("all");
  let viewportWidth = $state(1100);
  const modFilter = $derived<ModListFilter>({
    enabled: enabledFilter === "all" ? null : enabledFilter === "enabled",
    warnings: warningFilter === "all" ? null : warningFilter === "warnings",
    loader: loaderFilter === "all" ? null : (loaderFilter as LoaderKind),
  });
  const hasDetail = $derived(
    artifact !== null || document !== null || detailLoading,
  );
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;
  let detailGeneration = 0;
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  onMount(() => {
    void initialize();
  });
  onDestroy(() => {
    stopped = true;
    generation++;
    detailGeneration++;
    clearTimeout(timer);
    clearTimeout(searchTimer);
  });

  async function initialize() {
    try {
      info = await readBootstrapInfo();
      await refresh();
    } catch (cause) {
      error = errorLabel(cause);
    }
  }
  async function refresh(preferred?: string) {
    records = await desktop.instances();
    selectedId =
      preferred ??
      (records.some((item) => item.id === selectedId)
        ? selectedId
        : (records[0]?.id ?? ""));
    await loadPage();
  }
  function select(id: string) {
    if (operationBusy) return;
    selectedId = id;
    query = "";
    search = "";
    enabledFilter = "all";
    warningFilter = "all";
    loaderFilter = "all";
    offset = 0;
    editVisible = false;
    removeVisible = false;
    void loadPage();
  }
  async function loadPage() {
    const request = ++generation;
    detailGeneration++;
    artifact = null;
    inspection = null;
    document = null;
    detailLoading = false;
    if (!selectedId) {
      configs = [];
      total = 0;
      return;
    }
    const id = selectedId;
    const currentTab = tab;
    loading = true;
    try {
      if (currentTab === "report") {
        const result = await desktop.report(id);
        if (request === generation) report = result;
      } else if (currentTab === "mods") {
        total = 0;
      } else {
        const result = await desktop.configs(id, search, offset);
        if (request === generation) {
          total = result.total;
          configs = result.items;
        }
      }
    } catch (cause) {
      if (request === generation) error = errorLabel(cause);
    } finally {
      if (request === generation) loading = false;
    }
  }
  function switchTab(next: typeof tab) {
    if (operationBusy) return;
    tab = next;
    offset = 0;
    query = "";
    search = "";
    void loadPage();
  }
  function searchFiles() {
    clearTimeout(searchTimer);
    if (operationBusy) return;
    search = query;
    offset = 0;
    void loadPage();
  }
  function openModAction(action: ModAction) {
    operationSession++;
    modAction = action;
    manageVisible = true;
  }
  async function add(pick: boolean) {
    if (task?.state === "running") return;
    busy = true;
    error = "";
    try {
      const added = pick ? await desktop.pick() : await desktop.add(path, name);
      if (added) {
        addVisible = false;
        path = "";
        name = "";
        offset = 0;
        await refresh(added.id);
        await startScan();
      }
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      busy = false;
    }
  }
  async function startScan() {
    if (!selectedId || task?.state === "running") return;
    busy = true;
    error = "";
    try {
      // 通道负责终态通知，轮询读取合并后的进度，避免消息积压。
      const started = await desktop.scan(selectedId, (finished) => {
        if (!stopped) void acceptTask(finished);
      });
      if (!task || task.id !== started.id) task = started;
      if (task.state === "running") schedulePoll();
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      busy = false;
    }
  }
  function schedulePoll() {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      if (stopped || task?.state !== "running") return;
      try {
        await acceptTask(await desktop.task(task.id));
      } catch (cause) {
        error = errorLabel(cause);
      }
      if (!stopped && task?.state === "running") schedulePoll();
    }, 500);
  }
  async function acceptTask(next: ScanTask) {
    if (task?.id === next.id && task.state !== "running") return;
    if (task && task.id !== next.id && task.state === "running") return;
    task = next;
    if (next.state !== "running") {
      clearTimeout(timer);
      if (next.state === "completed") {
        if (selectedId === next.instanceId) offset = 0;
        await refresh();
      }
      if (next.errorCode) error = issueLabel(next.errorCode);
    }
  }
  async function cancelScan() {
    if (!task) return;
    try {
      await desktop.cancel(task.id);
    } catch (cause) {
      error = errorLabel(cause);
    }
  }
  async function selectMod(id: string) {
    if (operationBusy) return;
    const request = ++detailGeneration;
    detailLoading = true;
    artifact = null;
    try {
      const value = await desktop.mod(selectedId, id);
      if (request === detailGeneration) artifact = value;
    } catch (cause) {
      if (request === detailGeneration) error = errorLabel(cause);
    } finally {
      if (request === detailGeneration) detailLoading = false;
    }
  }
  async function selectConfig(value: ConfigSummary) {
    const request = ++detailGeneration;
    detailLoading = true;
    inspection = null;
    document = value;
    try {
      const result = await desktop.config(selectedId, value.id);
      if (request === detailGeneration) inspection = result;
    } catch (cause) {
      if (request === detailGeneration) error = errorLabel(cause);
    } finally {
      if (request === detailGeneration) detailLoading = false;
    }
  }
  function openEnvironment() {
    if (!instance) return;
    editName = instance.name;
    minecraft = instance.environment.minecraftVersion ?? "";
    loader = instance.environment.loader;
    loaderVersion = instance.environment.loaderVersion ?? "";
    side = instance.environment.side;
    editVisible = !editVisible;
  }
  async function saveEnvironment(manual: boolean) {
    if (!instance) return;
    busy = true;
    error = "";
    try {
      await desktop.update(instance.id, editName, {
        minecraftVersion: minecraft.trim() || null,
        loader,
        loaderVersion: loaderVersion.trim() || null,
        side,
        manual,
        evidence: [],
      });
      editVisible = false;
      await refresh();
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      busy = false;
    }
  }
  async function remove() {
    if (!instance) return;
    busy = true;
    error = "";
    try {
      await desktop.remove(instance.id);
      removeVisible = false;
      offset = 0;
      await refresh();
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window bind:innerWidth={viewportWidth} />
<a class="skip-link" href="#main-content">跳转到主要内容</a>
<div class="app-shell">
  <aside class="sidebar" aria-label="实例导航">
    <div class="brand">
      <svg aria-hidden="true" viewBox="0 0 40 40"
        ><path
          d="M5 5h13v13H5zM22 5h13v13H22zM5 22h13v13H5z"
          fill="currentColor"
        /><path
          d="M22 22h13v13H22z"
          fill="none"
          stroke="currentColor"
          stroke-width="3"
        /></svg
      >
      <div><strong>MMCM</strong><span>模组配置管理</span></div>
    </div>
    <div class="sidebar-heading">
      <h2>游戏实例</h2>
      <span>{records.length}</span>
    </div>
    <nav aria-label="已接入的游戏实例">
      {#each records as item (item.id)}<button
          class="instance-item"
          class:active={selectedId === item.id}
          aria-current={selectedId === item.id ? "page" : undefined}
          disabled={operationBusy}
          onclick={() => select(item.id)}
          ><strong>{item.name}</strong><span
            >{item.environment.minecraftVersion ?? "未知版本"} / {loaderLabel[
              item.environment.loader
            ]}</span
          ></button
        >{/each}{#if !records.length}<p class="muted sidebar-empty">
          接入游戏目录，建立模组清单。
        </p>{/if}
    </nav>
    <button
      class="add-button"
      disabled={busy || operationBusy || task?.state === "running"}
      onclick={() => {
        addVisible = true;
      }}>＋ 添加实例</button
    >
    <div class="runtime" aria-live="polite">
      {#if info}<span data-testid="desktop-connected">桌面核心已连接</span
        ><small>v{info.appVersion} · 索引 {info.databaseVersion}</small>{/if}
      <details>
        <summary>本地数据位置</summary>
        <p>{info?.dataDirectory ?? "等待桌面连接"}</p>
      </details>
    </div>
  </aside>
  <main id="main-content" tabindex="-1">
    <header class="page-header">
      <div>
        <h1 use:tooltip={instance?.name}>{instance?.name ?? "接入游戏实例"}</h1>
        {#if instance}<div class="environment-line">
            <strong
              >Minecraft {instance.environment.minecraftVersion ??
                "未知版本"}</strong
            ><span
              >{loaderLabel[instance.environment.loader]}
              {instance.environment.loaderVersion ?? ""}</span
            ><span
              >{instance.environment.side === "client"
                ? "客户端"
                : instance.environment.side === "server"
                  ? "服务端"
                  : "运行端未知"}</span
            >
          </div>{:else}<p class="muted">
            为不同游戏版本管理模组组成、版本与启用状态。
          </p>{/if}
      </div>
      <span class="readonly-badge"
        >{instance?.readOnly === false ? "已允许模组修改" : "只读接入"}</span
      >
    </header>
    {#if error}<div class="error-message" role="alert">
        <span>{error}</span><button
          onclick={() => {
            error = "";
          }}
          aria-label="关闭错误提示">关闭</button
        >
      </div>{/if}
    {#if instance}<section class="instance-header" aria-label="运行环境">
        <p class="path" use:tooltip={instance.gameDirectory}>
          {instance.gameDirectory}
        </p>
        <div class="actions">
          <button
            disabled={task?.state === "running" || busy || operationBusy}
            onclick={startScan}>重新扫描</button
          ><button onclick={openEnvironment} disabled={busy || operationBusy}
            >校正环境</button
          ><button
            class="quiet"
            onclick={() => {
              removeVisible = true;
            }}
            disabled={task?.state === "running" || busy || operationBusy}
            >移除关联</button
          ><span
            class="muted scan-time"
            use:tooltip={instance.scannedAt ?? "尚未扫描"}
            >{instance.environment.manual
              ? "用户校正 · "
              : ""}{instance.scannedAt
              ? `上次扫描 ${new Date(instance.scannedAt).toLocaleTimeString("zh-CN")}`
              : "尚未扫描"}</span
          >
        </div>
        {#if instance.sharedInstanceIds.length}<p class="notice compact">
            与 {instance.sharedInstanceIds.length} 个入口共用同一物理目录，操作影响同一组文件。
          </p>{/if}
      </section>{/if}
    {#if task}<section
        class="task-status"
        aria-live="polite"
        data-testid="scan-status"
      >
        <div>
          <strong
            >{records.find((i) => i.id === task?.instanceId)?.name ??
              "实例"}：{task.state === "running"
              ? "正在扫描"
              : task.state === "completed"
                ? "扫描完成"
                : task.state === "cancelled"
                  ? "扫描已取消，保留原索引"
                  : "扫描失败，保留原索引"}</strong
          >{#if task.state === "running"}<span
              >{task.phase === "mods"
                ? "模组信息与指纹"
                : task.phase === "configs"
                  ? "配置文件清单"
                  : "运行环境"}
              {task.total > 0 ? `${task.processed} / ${task.total}` : ""}</span
            >{/if}
        </div>
        {#if task.state === "running"}{#if task.total > 0}<progress
              max={task.total}
              value={task.processed}
              aria-label="扫描进度"
            ></progress>{/if}<button onclick={cancelScan}>取消扫描</button
          >{:else}<button
            onclick={() => {
              task = null;
            }}>收起</button
          >{/if}
      </section>{/if}
    {#if instance}<section class="catalog" aria-label="实例文件清单">
        <div class="catalog-toolbar">
          <nav class="tabs" aria-label="清单类型">
            <button
              class:active={tab === "mods"}
              aria-pressed={tab === "mods"}
              disabled={operationBusy}
              onclick={() => switchTab("mods")}
              >模组 <span>{instance.artifactCount}</span></button
            ><button
              class:active={tab === "configs"}
              aria-pressed={tab === "configs"}
              disabled={operationBusy}
              onclick={() => switchTab("configs")}
              >运行时配置 <span>{instance.configCount}</span></button
            ><button
              class:active={tab === "report"}
              aria-pressed={tab === "report"}
              disabled={operationBusy}
              onclick={() => switchTab("report")}>识别报告</button
            >
          </nav>
          <div class="catalog-actions">
            <button
              class="primary"
              disabled={busy || operationBusy || task?.state === "running"}
              onclick={() => openModAction("import")}
              data-testid="open-mod-operations">添加模组</button
            ><button
              disabled={busy || operationBusy || task?.state === "running"}
              onclick={() => {
                operationSession++;
                manageVisible = true;
              }}
              data-testid="open-mod-history">操作与历史</button
            >
          </div>
        </div>
        {#if tab !== "report"}<div class="filter-toolbar">
            <form
              class="search"
              onsubmit={(event) => {
                event.preventDefault();
                searchFiles();
              }}
            >
              <label class="sr-only" for="search"
                >{tab === "mods"
                  ? "搜索名称、Mod ID 或文件路径"
                  : "搜索配置文件路径"}</label
              ><input
                id="search"
                bind:value={query}
                maxlength="256"
                disabled={operationBusy}
                placeholder={tab === "mods"
                  ? "名称、Mod ID、文件路径"
                  : "配置文件路径"}
                oninput={() => {
                  clearTimeout(searchTimer);
                  searchTimer = setTimeout(searchFiles, 200);
                }}
              /><button disabled={operationBusy}>搜索</button>
            </form>
            {#if tab === "mods"}
              <div class="filter-label">
                <Dropdown
                  label="启用状态"
                  hideLabel
                  testId="enabled-filter"
                  bind:value={enabledFilter}
                  disabled={operationBusy}
                  onchange={() => void loadPage()}
                  options={[
                    { value: "all", label: "全部状态" },
                    { value: "enabled", label: "已启用" },
                    { value: "disabled", label: "已禁用" },
                  ]}
                />
              </div>
              <div class="filter-label">
                <Dropdown
                  label="加载器"
                  hideLabel
                  testId="loader-filter"
                  bind:value={loaderFilter}
                  disabled={operationBusy}
                  onchange={() => void loadPage()}
                  options={[
                    { value: "all", label: "全部加载器" },
                    { value: "neoForge", label: "NeoForge" },
                    { value: "fabric", label: "Fabric" },
                    { value: "forge", label: "Forge" },
                    { value: "unknown", label: "身份未知" },
                  ]}
                />
              </div>
              <div class="filter-label">
                <Dropdown
                  label="识别状态"
                  hideLabel
                  testId="warning-filter"
                  bind:value={warningFilter}
                  disabled={operationBusy}
                  onchange={() => void loadPage()}
                  options={[
                    { value: "all", label: "全部识别状态" },
                    { value: "warnings", label: "有异常或未知项" },
                    { value: "clean", label: "无读取警告" },
                  ]}
                />
              </div>
            {/if}
          </div>{/if}
        {#if loading}<p class="empty" role="status">
            正在读取清单…
          </p>{:else if tab === "report"}<!-- svelte-ignore a11y_no_noninteractive_tabindex (报告滚动区域需支持键盘聚焦和翻页阅读。) -->
          <div
            class="scan-report"
            tabindex="0"
            role="region"
            aria-label="识别报告内容"
          >
            <h2>识别依据</h2>
            {#each instance.environment.evidence as evidence}<p>
                {evidence === "ENVIRONMENT_AMBIGUOUS"
                  ? issueLabel(evidence)
                  : evidence}
              </p>{/each}{#if !instance.environment.evidence.length}<p>
                没有可确认的运行环境声明，请使用“校正环境”。
              </p>{/if}{#if report}<p>
                共读取 {report.artifactCount} 个 JAR 文件、{report.declarationCount}
                个模组声明、{report.configCount} 个配置文件。
              </p>
              <h2>扫描说明</h2>
              {#each report.warnings as warning}<p class="notice">
                  {issueLabel(warning)}
                </p>{/each}{#if !report.warnings.length}<p>
                  本次扫描没有文件读取警告。
                </p>{/if}{/if}
            <p class="muted">
              扫描限定在
              mods、.mmcm-disabled、config、defaultconfigs。运行时配置是辅助信息；未知身份与约束不代表已兼容。
            </p>
          </div>{:else}
          <div class="catalog-body" class:has-detail={hasDetail}>
            <div class="file-list" inert={hasDetail && viewportWidth <= 1000}>
              {#if tab === "mods"}<VirtualModList
                  instanceId={instance.id}
                  revision={instance.scannedAt}
                  {search}
                  filter={modFilter}
                  selectedId={artifact?.id ?? ""}
                  disabled={operationBusy}
                  onselect={selectMod}
                />{:else}<!-- svelte-ignore a11y_no_noninteractive_tabindex (配置滚动区域需支持键盘聚焦和翻页阅读。) -->
                <div
                  class="config-scroll"
                  tabindex="0"
                  role="region"
                  aria-label="运行时配置清单"
                >
                  {#if total === 0}<div class="empty">
                      <h2>没有匹配的配置文件</h2>
                      <p class="muted">调整关键词，或重新扫描实例。</p>
                    </div>{/if}{#each configs as item (item.id)}<button
                      class="file-row"
                      class:selected={document?.id === item.id}
                      disabled={operationBusy}
                      onclick={() => selectConfig(item)}
                      data-testid="config-row"
                      ><div>
                        <strong>{item.relativePath}</strong><span
                          class="file-path"
                          >{item.scope === "defaultTemplate"
                            ? "默认模板"
                            : "实例配置"} · {item.format === "text"
                            ? "文本只读"
                            : item.format.toUpperCase()}</span
                        >
                      </div>
                      <div class="row-meta">
                        <span
                          >{(Number(item.sizeBytes) / 1024).toFixed(1)} KiB</span
                        >{#if item.issues.length}<small class="warning"
                            >{issueLabel(item.issues[0])}</small
                          >{/if}
                      </div></button
                    >{/each}
                </div>
                <div class="pagination">
                  <span
                    >{total
                      ? `${offset + 1}–${Math.min(offset + 25, total)} / ${total}`
                      : "0 个文件"}</span
                  ><button
                    disabled={operationBusy || offset === 0}
                    onclick={() => {
                      offset -= 25;
                      void loadPage();
                    }}>上一页</button
                  ><button
                    disabled={operationBusy || offset + 25 >= total}
                    onclick={() => {
                      offset += 25;
                      void loadPage();
                    }}>下一页</button
                  >
                </div>{/if}
            </div>
            {#if hasDetail}<!-- svelte-ignore a11y_no_noninteractive_tabindex (详情滚动区域需支持键盘聚焦和翻页阅读。) -->
              <aside class="file-detail" aria-label="选中文件详情" tabindex="0">
                <div class="detail-heading">
                  <h2>文件详情</h2>
                  <button
                    onclick={() => {
                      detailGeneration++;
                      artifact = null;
                      document = null;
                      inspection = null;
                      detailLoading = false;
                    }}>关闭详情</button
                  >
                </div>
                {#if detailLoading}<p role="status">
                    正在读取详情…
                  </p>{:else if artifact}<p class="path">
                    {artifact.relativePath}
                  </p>
                  <dl>
                    <div>
                      <dt>状态</dt>
                      <dd>{artifact.enabled ? "已启用" : "已禁用"}</dd>
                    </div>
                    <div>
                      <dt>来源</dt>
                      <dd>
                        {artifact.source === "local"
                          ? "本地文件，平台身份未确认"
                          : artifact.source}
                      </dd>
                    </div>
                    <div>
                      <dt>大小</dt>
                      <dd>
                        {(Number(artifact.sizeBytes) / 1024).toFixed(1)} KiB
                      </dd>
                    </div>
                    <div>
                      <dt>SHA-256</dt>
                      <dd class="hash">
                        {artifact.sha256 ?? "未取得完整指纹"}
                      </dd>
                    </div>
                  </dl>
                  <div class="file-actions">
                    <button
                      disabled={operationBusy || task?.state === "running"}
                      onclick={() =>
                        openModAction(artifact!.enabled ? "disable" : "enable")}
                      >{artifact.enabled ? "禁用" : "启用"}</button
                    ><button
                      disabled={operationBusy || task?.state === "running"}
                      onclick={() => openModAction("replace")}>替换版本</button
                    ><button
                      disabled={operationBusy || task?.state === "running"}
                      onclick={() => openModAction("copy")}>复制／移动</button
                    ><button
                      disabled={operationBusy || task?.state === "running"}
                      onclick={() => openModAction("remove")}>移除</button
                    >
                  </div>
                  {#each artifact.issues as issue}<p class="notice">
                      {issueLabel(issue)}
                    </p>{/each}{#each artifact.mods as mod}<section
                      class="mod-declaration"
                    >
                      <h3>{mod.name}</h3>
                      <dl>
                        <div>
                          <dt>Mod ID</dt>
                          <dd>{mod.id}</dd>
                        </div>
                        <div>
                          <dt>版本</dt>
                          <dd>{mod.version ?? "未确认"}</dd>
                        </div>
                        <div>
                          <dt>加载器</dt>
                          <dd>{loaderLabel[mod.loader]}</dd>
                        </div>
                        <div>
                          <dt>位置</dt>
                          <dd>
                            {mod.nestedPath
                              ? `嵌套：${mod.nestedPath}`
                              : "顶层声明"}
                          </dd>
                        </div>
                        <div>
                          <dt>运行侧</dt>
                          <dd>
                            {mod.environment === "*"
                              ? "客户端与服务端"
                              : mod.environment === "client"
                                ? "客户端"
                                : mod.environment === "server"
                                  ? "服务端"
                                  : "未确认"}
                          </dd>
                        </div>
                        {#if mod.authors.length}<div>
                            <dt>作者</dt>
                            <dd>{mod.authors.join("、")}</dd>
                          </div>{/if}
                      </dl>
                      {#if mod.description}<p class="description">
                          {mod.description}
                        </p>{/if}{#if mod.provides.length}<p class="path">
                          提供别名：{mod.provides.join("、")}
                        </p>{/if}{#if mod.dependencies.length}<details>
                          <summary>{mod.dependencies.length} 项依赖声明</summary
                          >
                          <ul>
                            {#each mod.dependencies as dep}<li>
                                <strong>{dep.id}</strong>
                                {dep.constraint}<br /><small class="muted"
                                  >{dep.kind} / {dep.side}</small
                                >
                              </li>{/each}
                          </ul>
                        </details>{/if}
                    </section>{/each}{:else if document}<p class="path">
                    {document.relativePath}
                  </p>
                  {#if inspection}<p>
                      {inspection.readOnlyReason
                        ? issueLabel(inspection.readOnlyReason)
                        : "已解析，当前界面仅查看运行时配置"}
                    </p>
                    <p class="muted">
                      {inspection.entries.length} 个已识别配置项 · 内容指纹
                      <span class="hash">{inspection.sourceSha256}</span>
                    </p>
                    {#if inspection.text !== null}<pre
                        data-testid="config-text">{inspection.text.slice(
                          0,
                          200000,
                        )}</pre>
                      {#if inspection.text.length > 200000}<p class="notice">
                          界面仅显示前 200,000 个字符。
                        </p>{/if}{:else}<p>
                        无法以支持的文本编码查看。
                      </p>{/if}{/if}{/if}
              </aside>{/if}
          </div>
        {/if}
      </section>{:else}<section class="welcome">
        <h2>接入一个游戏版本</h2>
        <p class="muted">
          选择实际 gameDir。新实例默认只读，之后可明确允许模组文件修改。
        </p>
        <button
          class="primary"
          disabled={!info || busy}
          onclick={() => {
            addVisible = true;
          }}>添加实例</button
        >
      </section>{/if}
  </main>
</div>
<Modal bind:open={addVisible} title="添加游戏实例" {busy}
  ><section class="add-panel">
    <h2>选择实际游戏目录</h2>
    <p class="muted">选择包含 mods、config 的目录，版本信息可在接入后校正。</p>
    <button
      class="primary"
      disabled={busy || !info || task?.state === "running"}
      onclick={() => add(true)}>选择文件夹</button
    >
    <details>
      <summary>手动输入目录</summary>
      <form
        onsubmit={(event) => {
          event.preventDefault();
          void add(false);
        }}
      >
        <label
          >实例名称<input bind:value={name} maxlength="80" required /></label
        ><label
          >游戏目录<input
            bind:value={path}
            required
            placeholder="例如 D:\Minecraft\instances\我的整合包"
          /></label
        ><button disabled={busy || !info || !path.trim() || !name.trim()}
          >接入并扫描</button
        >
      </form>
    </details>
  </section></Modal
>
<Modal bind:open={editVisible} title="校正实例环境" {busy}
  ><form
    class="environment-form"
    onsubmit={(event) => {
      event.preventDefault();
      void saveEnvironment(true);
    }}
  >
    <label
      >实例名称<input bind:value={editName} required maxlength="80" /></label
    ><label
      >Minecraft 版本<input
        bind:value={minecraft}
        maxlength="128"
        placeholder="未知可留空"
      /></label
    ><Dropdown
      label="加载器"
      bind:value={loader}
      options={[
        { value: "unknown", label: "未知" },
        { value: "neoForge", label: "NeoForge" },
        { value: "fabric", label: "Fabric" },
        { value: "forge", label: "Forge（读取参考）" },
      ]}
    />
    <label>加载器版本<input bind:value={loaderVersion} maxlength="128" /></label
    ><Dropdown
      label="运行端"
      bind:value={side}
      options={[
        { value: "unknown", label: "未知" },
        { value: "client", label: "客户端" },
        { value: "server", label: "服务端" },
      ]}
    />
    <div class="form-actions">
      <button class="primary" disabled={busy}>保存登记信息</button><button
        type="button"
        disabled={busy}
        onclick={() => saveEnvironment(false)}>恢复自动识别</button
      >
    </div>
    <p class="muted">登记环境信息不会安装或升级游戏。</p>
  </form></Modal
>
<Modal bind:open={removeVisible} title="移除管理关联" {busy}
  ><p>移除“{instance?.name}”的管理关联，游戏文件将保留。</p>
  <div class="form-actions">
    <button disabled={busy} onclick={remove}>确认移除关联</button><button
      disabled={busy}
      onclick={() => {
        removeVisible = false;
      }}>取消</button
    >
  </div></Modal
>
{#if instance}<Modal
    bind:open={manageVisible}
    title="模组文件操作与恢复"
    busy={operationBusy}
    ><ModOperations
      {instance}
      {records}
      {artifact}
      sessionKey={operationSession}
      bind:action={modAction}
      disabled={busy || task?.state === "running"}
      bind:operationBusy
      onchange={async () => {
        await refresh();
      }}
    /></Modal
  >{/if}
