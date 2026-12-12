<script lang="ts">
  import InstanceDetails from "./InstanceDetails.svelte";
  import ConfigEditor from "./ConfigEditor.svelte";
  import GroupDetails from "./GroupDetails.svelte";
  import Dropdown from "../components/Dropdown.svelte";
  import ActionIcon from "../components/ActionIcon.svelte";
  import { groupLoaders } from "./selectOptions";
  import LibraryPage from "./LibraryPage.svelte";
  import { createLibraryBrowser } from "./libraryBrowser.svelte";
  import OperationRecord from "./OperationRecord.svelte";
  import { invalidateChanges } from "./refreshCoordinator";
  import type { ChangeScope } from "../generated/Commands";
  import { FileOperations } from "./fileOperations.svelte";
  import ModpackPage from "./ModpackPage.svelte";
  import { ModpackSession } from "./modpackSession.svelte";
  import SettingsPage from "./SettingsPage.svelte";
  import { createInstanceBrowser } from "./instanceBrowser.svelte";
  import { GroupEditor, emptyGroup } from "./groupEditor.svelte";
  import { formatError } from "./errors";
  import type { ApplyMode, InstanceActionKind } from "../generated/Commands";
  import { tooltip } from "../components/tooltip";
  import { changePage, expand, finishPageMotion, motionDuration, rearrange } from "../components/motion";
  import { onMount, tick } from "svelte";
  import { cubicOut } from "svelte/easing";
  import Modal from "../components/Modal.svelte";
  import ModFileInfo from "./ModFileInfo.svelte";
  import OnlinePanel from "./OnlinePanel.svelte";
  import Toasts from "../components/Toasts.svelte";
  import { notify } from "../components/toasts";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { compareNames, modInformation } from "./modInformation";
  import {
    onlineRevision,
    fileInformation,
    refreshOnlineInformation,
    loadOnlineInformation,
  } from "./online";
  import type { OnlineRequest } from "../generated/Online";
  import ModVersions from "./ModVersions.svelte";
  import { clearIconMemory } from "./icons";
  import TitleBar from "./TitleBar.svelte";
  import MinecraftVersionSelect from "./MinecraftVersionSelect.svelte";
  import MigrationPanel from "./MigrationPanel.svelte";
  import { initializeAppearance } from "./appearance";
  import { manager } from "./api";
  import type {
    LibraryCatalog,
    LibraryFile,
    LibraryIntent,
    LibraryPreview,
    ModGroup,
    ManagedInstance,
    InstanceFile,
  } from "../generated/Library";
  import type { ModDeclaration } from "../generated/Instances";
  let data = $state<LibraryCatalog>({
    revision: 0,
    libraryRoot: null,
    files: [],
    groups: [],
    instances: [],
    tags: {},
    gameRoots: [],
    recentAppends: {},
  });
  let section = $state<
    "library" | "groups" | "instances" | "modpacks" | "settings"
  >("library");
  let overview: HTMLDivElement;
  let navigationRequest = 0;
  let refreshing = $state(false);
  let busy = $state(false),
    message = $state(""),
    error = $state("");
  let groupSaveMessage = $state<{ text: string; failed: boolean } | null>(null);
  let groupDetailVisit = 0;
  let libraryPath = $state(""),
    residuals = $state<string[]>([]);
  const groupEditor = new GroupEditor();
  const libraryBrowser = createLibraryBrowser(() => data);
  const {
    ids,
    displayed,
    label,
    versions,
    mc,
    loaderText,
    identities,
    libraryFile,
    dependencyNames,
  } = libraryBrowser;
  let selectedPaths = $state<string[]>([]);
  let groupSelected = $derived(groupEditor.selected);
  let instanceId = $state(""),
    targetInstance = $state(""),
    groupId = $state("");
  let groupTarget = $state(""),
    groupApplyMode = $state<ApplyMode>("append"),
    copyGroupId = $state("");
  let deletingInstance = $state<ManagedInstance | null>(null),
    instanceDeletionOpen = $state(false),
    instanceDeletionError = $state("");
  const browser = createInstanceBrowser(manager.files, manager.counts);
  let files = $derived(browser.files);
  let draft = $derived(groupEditor.draft);
  let panel = $state<"" | "group" | "instance">("");
  let instanceListReady = $state(false);
  let filesLoading = $derived(browser.loading),
    filesError = $derived(browser.error);
  let counts = $derived(browser.counts);
  let groupRefresh: Promise<void> | null = null;
  let panelOrigin: HTMLElement | null = null;
  let editing = $state<{instance:string; file:InstanceFile; modId:string} | null>(null);
  let editor: ConfigEditor | undefined = $state();
  let editorOrigin: HTMLElement | null = null;
  function openConfig(file: InstanceFile) {
    if (!currentInstance || !file.mods.length) return;
    finishPageMotion();
    editorOrigin = document.activeElement as HTMLElement;
    editing = {instance: currentInstance.id, file, modId: (file.mods.find(m => !m.nestedPath) ?? file.mods[0]).id};
  }
  async function closeConfig() {
    editing = null;
    await tick();
    if (!editing && panel === "instance") editorOrigin?.focus({preventScroll:true});
  }
  let groupEnvironment = $state(emptyInstance().environment);
  const operations = new FileOperations(manager);
  let preview = $derived(operations.preview),
    previewOpen = $derived(operations.open),
    force = $derived(operations.force);
  let failureOpen = $state(false),
    failureMessage = $state("");
  let previewIntent = $derived(operations.intent);
  const deletingGroup = $derived.by(() => {
    const intent = previewIntent;
    if (intent?.kind === "deleteGroup")
      return data.groups.find((group) => group.id === intent.id);
  });
  const importingPreview = $derived(
    previewIntent?.kind === "import" ||
      (previewIntent?.kind === "instanceAction" &&
        previewIntent.action === "import"),
  );
  let dialog = $state(""),
    dialogOpen = $state(false),
    inputPaths = $state(""),
    replacementId = $state("");
  let form = $state<ManagedInstance>(emptyInstance()),
    importMods = $state(false),
    groupName = $state(""),
    repairOld = $state(""),
    repairNew = $state(""),
    repairAll = $state(false);
  let replaceGroupConflicts = $state(false);
  let pickerMode = $state<"group" | "append">("group"),
    appendGroupId = $state("");
  let statePicker = $state(false),
    stateSearch = $state(""),
    statePage = $state(0),
    stateFiles = $state.raw<InstanceFile[]>([]),
    desiredStates = $state<Record<string, boolean>>({});
  let stateSaveIssue = $state<{
    messages: string[];
    canOverride: boolean;
  } | null>(null);
  let acceptStateWarnings = $state(false);
  const stateMatches = $derived(
    stateFiles.filter(
      (f) =>
        !stateSearch ||
        `${label(f)} ${f.name} ${ids(f.mods).join(" ")}`
          .toLowerCase()
          .includes(stateSearch.toLowerCase()),
    ),
  );
  const stateChanges = $derived(
    stateFiles.filter((f) => desiredStates[f.path] !== f.enabled),
  );
  let memberPicker = $state(false),
    memberSearch = $state(""),
    memberPage = $state(0),
    memberIds = $state<string[]>([]),
    memberError = $state("");
  let appendFlow = $state(false);
  const memberMatches = $derived(
    data.files.filter(
      (f) =>
        !f.missing &&
        (!memberSearch ||
          `${label(f)} ${f.name} ${ids(f.mods).join(" ")}`
            .toLowerCase()
            .includes(memberSearch.toLowerCase())),
    ),
  );
  let groupEntrySort = $derived(groupEditor.sort);
  let rootManagerOpen = $state(false),
    rootPath = $state(""),
    rootIsolated = $state(true);
  let instanceView = $state("roots"),
    expandedRoots = $state<string[]>([]);
  const gameRoots = $derived(data.gameRoots || []);
  const groupedIds = $derived(
    new Set(gameRoots.flatMap((root) => root.instanceIds)),
  );
  const sortedInstances = $derived(
    data.instances
      .slice()
      .sort((a, b) => compareNames(a.name, b.name)),
  );
  const rootIntent = (intent: LibraryIntent | null) =>
    !!intent &&
    ["addGameRoot", "scanGameRoot", "removeGameRoot"].includes(intent.kind);
  const duplicateInstanceNames = $derived.by(() => {
    const seen = new Set<string>();
    const duplicates = new Set<string>();
    for (const instance of data.instances) {
      if (seen.has(instance.name)) duplicates.add(instance.name);
      seen.add(instance.name);
    }
    return duplicates;
  });
  const instanceOptions = $derived(
    sortedInstances.map((instance) => ({
      value: instance.id,
      label: duplicateInstanceNames.has(instance.name)
        ? `${instance.name} (${instance.directory})`
        : instance.name,
      description: duplicateInstanceNames.has(instance.name)
        ? undefined
        : instance.directory,
    })),
  );
  async function pickGameRoot() {
    await perform(async () => {
      const paths = await manager.pick(true);
      if (paths[0]) rootPath = paths[0];
    });
  }
  async function manageRoot(intent: LibraryIntent) {
    rootManagerOpen = false;
    await propose(intent);
  }
  let onlineOpen = $state(false);
  let onlineRequest = $state<OnlineRequest | null>(null);
  let recordsOpen = $state(false);
  let migrationSource = $state<ManagedInstance | null>(null);
  let migrationBlocked = $state(false);
  let packPage = $state<ModpackPage>();
  let packGroup = $state("");
  const packSession = new ModpackSession(onlineChanged);
  const keepPackImport = $derived(
    !!packSession.plan?.importing && (packSession.running || !!packSession.view),
  );
  const packExportCommitting = $derived(!keepPackImport && packSession.view?.state === "committing");
  async function startOnline(request: OnlineRequest) {
    onlineRequest = request;
    dialogOpen = false;
    onlineOpen = true;
  }
  async function refreshChanges(scope?: ChangeScope) {
    invalidateChanges(scope, browser);
    if (!scope || scope.conservative) {
      await load(false);
      return;
    }
    const fullCatalog =
      scope.catalog && (scope.fileIds.length > 0 || scope.locationsChanged);
    if (fullCatalog) {
      data = await manager.catalog(false);
    } else if (scope.catalog && scope.groupIds.length) {
      const groups = await Promise.all(
        scope.groupIds.map((id) => manager.groupDetails(id)),
      );
      const updated = new Map(
        scope.groupIds.map((id, index) => [id, groups[index]]),
      );
      const existing = new Set(data.groups.map((group) => group.id));
      data = {
        ...data,
        revision: scope.revision ?? data.revision,
        groups: [
          ...data.groups.map((group) =>
            updated.has(group.id) ? updated.get(group.id) : group,
          ),
          ...groups.filter((group) => group && !existing.has(group.id)),
        ].filter((group): group is ModGroup => !!group),
      };
    }
    if (!fullCatalog && scope.catalog && scope.directoriesChanged) {
      const summary = await manager.instanceSummary();
      data = { ...data, ...summary };
    }
    if (scope.revision !== null) data.revision = scope.revision;
    if (scope.locationsChanged)
      [libraryPath, residuals] = await manager.locations();
    reconcileCatalog();
    if (scope.instanceIds.length && scope.instanceFilesChanged) {
      await browser.refreshCounts(scope.instanceIds);
      if (panel === "instance" && scope.instanceIds.includes(instanceId))
        await loadInstance(instanceId);
    }
  }
  async function onlineChanged(scope?: ChangeScope) {
    try {
      await refreshChanges(scope);
    } catch (e) {
      error = formatError(e);
    }
  }
  const loaderNames: Record<string, string> = {
    vanilla: "原版",
    fabric: "Fabric",
    forge: "Forge",
    neoForge: "NeoForge",
    unknown: "未知",
  };
  const titles = {
    library: "模组库",
    groups: "Mod 组",
    instances: "游戏实例",
    modpacks: "整合包",
    settings: "设置",
  };
  const navigationPaths: Record<keyof typeof titles, string> = {
    library: "M3 4h4v12H3z M7 4h4v12H7z M12 5l3-1 4 11-3 1z",
    groups: "m10 3 7 4-7 4-7-4 7-4Z M3 10l7 4 7-4 M3 13l7 4 7-4",
    instances: "m10 2.8 7 4v7l-7 4-7-4v-7l7-4Z M3 6.8l7 4 7-4 M10 10.8v7",
    modpacks: "M3.5 7h13v10h-13z M2.5 4h15v3h-15z M8 11h4",
    settings: "M3 5h14 M3 10h14 M3 15h14 M7 3v4 M13 8v4 M8 13v4",
  };
  function groupReady(g: ModGroup) {
    return (
      ["fabric", "forge", "neoForge"].includes(g.loader) &&
      !!g.minecraftVersion?.trim()
    );
  }
  // Svelte 管理退场移除和中途反向，位移与底页裁剪由同一组 CSS 过渡驱动。
  function panelTransition(_node: HTMLElement) {
    return {
      duration: motionDuration("panel"),
      easing: cubicOut,
    };
  }
  function focusPanel(node: HTMLElement) {
    node.focus({ preventScroll: true });
  }
  function resetGroupSaveMessage() {
    groupDetailVisit += 1;
    groupSaveMessage = null;
  }
  function openPanel(kind: typeof panel) {
    finishPageMotion();
    resetGroupSaveMessage();
    panelOrigin = document.activeElement as HTMLElement;
    if (kind === "instance" && panel !== kind) instanceListReady = false;
    panel = kind;
  }
  async function closePanel() {
    if (migrationBlocked) return;
    resetGroupSaveMessage();
    onlineOpen = false;
    recordsOpen = false;
    panel = "";
    browser.close();
    await tick();
    panelOrigin?.focus({ preventScroll: true });
  }
  function handleEscape(event: KeyboardEvent) {
    if (
      event.key !== "Escape" ||
      !panel ||
      event.defaultPrevented ||
      event.repeat ||
      event.isComposing ||
      event.keyCode === 229 ||
      document.querySelector("dialog:modal, [popover]:popover-open")
    )
      return;
    event.preventDefault();
    if (editing) {
      editor?.requestExit();
      return;
    }
    void closePanel();
  }
  function clone<T>(value: T): T {
    return JSON.parse(JSON.stringify(value));
  }
  function emptyInstance(): ManagedInstance {
    return {
      id: "",
      name: "",
      directory: "",
      modsDirectory: "",
      environment: {
        minecraftVersion: null,
        loader: "unknown",
        loaderVersion: null,
        side: "unknown",
        manual: false,
        evidence: [],
      },
    };
  }
  const currentInstance = $derived(
    data.instances.find((i) => i.id === instanceId),
  );
  const currentGroup = $derived(data.groups.find((g) => g.id === groupId));
  const pageCount = $derived(
    Math.max(
      1,
      Math.ceil(
        (libraryBrowser.view === "identity"
          ? libraryBrowser.aggregates.length
          : libraryBrowser.matching.length) /
          (libraryBrowser.view === "identity" ? 50 : 100),
      ),
    ),
  );
  const blocked = $derived((preview?.blockers.length ?? 0) > 0);
  onMount(() => {
    void initializeAppearance();
    void perform(() => load(false));
    let disposed = false;
    let unlisten: UnlistenFn | undefined;
    void listen("instance-delete-close-blocked", () =>
      notify("正在删除实例，请等待操作完成。", "warning"),
    )
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  });
  async function loadCounts() {
    await browser.refreshCounts();
  }
  async function loadInstance(id: string, forceRefresh = false) {
    const result = await browser.open(id, forceRefresh);
    if (result && panel === "instance" && instanceId === id) {
      if (selectedPaths.length) {
        const present = new Set(result.map((file) => file.path));
        selectedPaths = selectedPaths.filter((path) => present.has(path));
      }
      libraryBrowser.page = Math.min(
        libraryBrowser.page,
        Math.max(0, Math.ceil(result.length / 100) - 1),
      );
    }
  }
  async function perform(work: () => Promise<void>, groupSaveVisit?: number) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await groupRefresh;
      await work();
    } catch (e) {
      if (groupSaveVisit !== undefined) {
        reportOperation(formatError(e), groupSaveVisit, true);
      } else {
        error = formatError(e);
        failureMessage = error;
        failureOpen = true;
      }
    } finally {
      busy = false;
    }
  }
  async function load(checkFiles = false, refreshFiles = true) {
    data = await manager.catalog(checkFiles);
    [libraryPath, residuals] = await manager.locations();
    reconcileCatalog();
    if (panel === "instance" && form.id && refreshFiles)
      void loadInstance(form.id, checkFiles);
    void loadCounts();
  }
  function reconcileCatalog() {
    if (!data.instances.some((i) => i.id === instanceId))
      instanceId = data.instances[0]?.id || "";
    if (!data.instances.some((i) => i.id === targetInstance))
      targetInstance = instanceId;
    if (groupId) {
      if (!groupEditor.reconcile(data.groups)) {
        groupId = "";
        groupEditor.draft = emptyGroup();
        if (panel === "group") void closePanel();
      }
    }
    libraryBrowser.selected = libraryBrowser.selected.filter((id) =>
      data.files.some((f) => f.id === id),
    );
    if (panel === "instance" && form.id) {
      const saved = data.instances.find((i) => i.id === form.id);
      if (saved) {
        form = clone(saved);
      } else panel = "";
    }
    if (libraryBrowser.detail)
      libraryBrowser.detail =
        data.files.find((f) => f.id === libraryBrowser.detail?.id) || null;
  }
  async function refresh() {
    clearIconMemory();
    await perform(async () => {
      refreshing = true;
      try {
        await load(true);
      } finally {
        refreshing = false;
      }
    });
  }
  async function navigate(next: typeof section, exportGroup = "") {
    if (migrationBlocked || packExportCommitting) return;
    if (editing) {
      editor?.requestExit(() => navigate(next, exportGroup));
      return;
    }
    const request = ++navigationRequest;
    if (next === section) {
      finishPageMotion();
      return;
    }
    if (section === "modpacks" && !keepPackImport && packPage && !(await packPage.leave())) return;
    if (next === "modpacks" && exportGroup && keepPackImport && packPage) {
      if (packSession.running) notify("整合包正在导入，结束后可导出。");
      else {
        if (!(await packPage.leave())) return;
        await tick();
      }
    }
    if (request !== navigationRequest) return;
    const order = Object.keys(titles);
    const direction = order.indexOf(next) < order.indexOf(section) ? -1 : 1;
    await changePage(overview, direction, keepPackImport, () => {
      if (request !== navigationRequest) return;
      packGroup = exportGroup;
      onlineOpen = false;
      recordsOpen = false;
      resetGroupSaveMessage();
      panel = "";
      browser.close();
      section = next;
      libraryBrowser.search = "";
      libraryBrowser.page = 0;
      selectedPaths = [];
      message = "";
    });
    if (request === navigationRequest && next === "instances") void loadCounts();
  }
  function openDialog(kind: string) {
    dialog = kind;
    dialogOpen = true;
    inputPaths = "";
  }
  async function pickFiles() {
    await perform(async () => {
      const paths = await manager.pick();
      inputPaths = [
        ...new Set([...inputPaths.split("\n").filter(Boolean), ...paths]),
      ].join("\n");
    });
  }
  function reportOperation(feedback: string, groupSaveVisit?: number, failed = false) {
    if (groupSaveVisit === undefined) message = feedback;
    else if (groupSaveVisit === groupDetailVisit && panel === "group")
      groupSaveMessage = { text: feedback, failed };
  }
  async function propose(intent: LibraryIntent) {
    const append =
      (intent.kind === "apply" && intent.mode === "append") ||
      (intent.kind === "instanceAction" && intent.action === "copy");
    if (append) {
      prepareAppend(intent);
      return;
    }
    appendFlow = false;
    let showConfirmation = false;
    await perform(async () => {
      const decision = await operations.prepare(intent);
      dialogOpen = false;
      if (decision === "unchanged") {
        message = ["已一致", ...(operations.preview?.notices || [])].join("\n");
        operations.clear();
        await load();
        if (rootIntent(intent)) rootManagerOpen = true;
      } else if (decision === "commit") await commitPreview();
      else showConfirmation = true;
    });
    if (showConfirmation) operations.open = true;
  }
  function prepareAppend(intent: LibraryIntent) {
    if (intent.kind === "apply") {
      void startOnline(
        intent.groupId
          ? {
              kind: "groupAppend",
              targetId: intent.instanceId,
              groupId: intent.groupId,
            }
          : {
              kind: "libraryAppend",
              targetId: intent.instanceId,
              fileIds: intent.fileIds,
            },
      );
    } else if (intent.kind === "instanceAction" && intent.targetId) {
      void startOnline({
        kind: "copy",
        sourceId: intent.instanceId,
        targetId: intent.targetId,
        paths: intent.paths,
      });
    }
  }
  async function execute() {
    await perform(commitPreview);
  }
  async function commitPreview({
    groupSaveVisit,
    notices = [],
  }: { groupSaveVisit?: number; notices?: string[] } = {}) {
    if (!preview) return;
    const groupIds = new Set(data.groups.map((g) => g.id));
    const instanceIds = new Set(data.instances.map((i) => i.id));
    const { result, skipped, intent } = await operations.commit();
    if (!result.success && groupSaveVisit === undefined) {
      failureMessage =
        result.message +
        (result.residualDirectory
          ? `\n保留位置：${result.residualDirectory}`
          : "");
      failureOpen = true;
    }
    const feedback = [
      result.message,
      ...(result.residualDirectory
        ? [`保留位置：${result.residualDirectory}`]
        : []),
      ...notices,
      ...skipped,
    ].join("\n");
    reportOperation(feedback, groupSaveVisit, !result.success);
    await refreshChanges(result.scope);
    if (groupSaveVisit === undefined || groupSaveVisit === groupDetailVisit) {
      if (intent?.kind === "saveGroup") groupEditor.reconcile(data.groups, true);
      const createdGroup = data.groups.find((g) => !groupIds.has(g.id));
      if (createdGroup) {
        groupId = createdGroup.id;
        groupEditor.draft = clone(createdGroup);
      }
    }
    if (result.success && intent?.kind === "setInstanceStates")
      statePicker = false;
    if (result.success && intent?.kind === "saveInstance")
      importMods = false;
    const createdInstance = data.instances.find((i) => !instanceIds.has(i.id));
    if (createdInstance && !rootIntent(intent)) {
      instanceId = createdInstance.id;
      targetInstance = createdInstance.id;
      if (section === "instances" && panel === "instance") {
        form = clone(createdInstance);
        panel = "instance";
        void loadInstance(instanceId, true);
      }
    }
    selectedPaths = [];
    if (rootIntent(intent)) {
      rootManagerOpen = true;
      rootPath = "";
      expandedRoots = gameRoots.map((root) => root.id);
    }
    libraryBrowser.page = 0;
  }
  async function importFiles() {
    const paths = inputPaths
      .split("\n")
      .map((v) => v.trim())
      .filter(Boolean);
    if (paths.length === 0) {
      error = "请选择文件或输入路径";
      return;
    }
    await propose({
      kind: "import",
      paths,
      instanceId: dialog === "instanceImport" ? instanceId : null,
    });
  }
  function chooseGroup(id: string) {
    groupId = id;
    const g = data.groups.find((g) => g.id === id);
    if (g) groupEditor.draft = clone(g);
    groupEditor.selected = [];
    openPanel("group");
    void refreshGroupFiles(id);
  }
  async function quickEditGroup(id: string) {
    chooseGroup(id);
    await tick();
    editMembers();
  }
  function openCopyGroup(group: ModGroup) {
    copyGroupId = group.id;
    groupName = `${group.name} 副本`;
    groupEnvironment = {
      ...emptyInstance().environment,
      loader: group.loader,
      minecraftVersion: group.minecraftVersion,
    };
    openDialog("copyGroup");
  }
  async function createCopiedGroup() {
    const group = data.groups.find((entry) => entry.id === copyGroupId);
    if (!group) return;
    await propose({
      kind: "saveGroup",
      group: {
        ...clone(group),
        id: "",
        name: groupName,
        loader: groupEnvironment.loader,
        minecraftVersion: groupEnvironment.minecraftVersion,
      },
    });
  }
  function refreshGroupFiles(id: string) {
    if (groupRefresh) return groupRefresh;
    groupRefresh = (async () => {
      try {
        const refreshed = await manager.catalog(false);
        // 不覆盖正在编辑的草稿；写操作等待此次读取，避免争用目录锁。
        if (refreshed.revision >= data.revision) data = refreshed;
      } catch (e) {
        if (panel === "group" && groupId === id) error = formatError(e);
      } finally {
        groupRefresh = null;
      }
    })();
    return groupRefresh;
  }
  function newGroup() {
    groupId = "";
    groupEditor.draft = { ...emptyGroup(), name: "新 Mod 组" };
    groupEditor.selected = [];
    openPanel("group");
  }
  async function saveGroup() {
    const groupSaveVisit = groupDetailVisit;
    const group = clone(draft);
    groupSaveMessage = null;
    await perform(async () => {
      const plan = await operations.stage({ kind: "saveGroup", group });
      if (plan.blockers.length) {
        operations.clear();
        throw new Error(plan.blockers.join("\n"));
      }
      await commitPreview({ groupSaveVisit });
    }, groupSaveVisit);
  }
  function editMembers() {
    pickerMode = "group";
    memberIds = draft.entries.map((e) => e.fileId);
    memberSearch = "";
    memberPage = 0;
    memberError = "";
    replaceGroupConflicts = false;
    memberPicker = true;
  }
  function toggleMember(id: string) {
    memberError = "";
    memberIds = memberIds.includes(id)
      ? memberIds.filter((v) => v !== id)
      : [...memberIds, id];
  }
  function confirmMembers() {
    if (pickerMode === "append") {
      if (!memberIds.length) {
        memberError = "请至少选择一个模组文件";
        return;
      }
      memberPicker = false;
      void propose({
        kind: "apply",
        instanceId,
        groupId: null,
        fileIds: [...memberIds],
        mode: "append",
      });
      return;
    }
    let chosen = [...memberIds];
    if (replaceGroupConflicts) {
      const added = chosen.filter(
        (id) => !draft.entries.some((e) => e.fileId === id),
      );
      const incoming = new Set(
        added.flatMap((id) => ids(libraryFile(id)?.mods || [])),
      );
      chosen = chosen.filter(
        (id) =>
          added.includes(id) ||
          !ids(libraryFile(id)?.mods || []).some((v) => incoming.has(v)),
      );
    }
    const seen = new Map<string, string>();
    for (const id of chosen) {
      for (const modId of ids(libraryFile(id)?.mods || [])) {
        if (seen.has(modId)) {
          memberError = `模组 ${modId} 选中了多个版本，请只保留一个；也可勾选替换组内旧版本。`;
          return;
        }
        seen.set(modId, id);
      }
    }
    groupEditor.draft = {
      ...draft,
      entries: chosen.map((fileId) => ({
        fileId,
        enabled:
          draft.entries.find((e) => e.fileId === fileId)?.enabled ?? true,
      })),
    };
    groupEditor.selected = groupSelected.filter((id) => chosen.includes(id));
    memberPicker = false;
  }
  function pickLibraryFiles() {
    pickerMode = "append";
    memberIds = [];
    memberSearch = "";
    memberPage = 0;
    memberError = "";
    memberPicker = true;
  }
  function editInstanceStates() {
    stateFiles = files;
    desiredStates = Object.fromEntries(files.map((f) => [f.path, f.enabled]));
    stateSearch = "";
    statePage = 0;
    resetStateSaveIssue();
    statePicker = true;
  }
  function resetStateSaveIssue() {
    stateSaveIssue = null;
    acceptStateWarnings = false;
  }
  async function saveInstanceStates() {
    const changes = stateChanges.map((f) => ({
      path: f.path,
      enabled: desiredStates[f.path],
    }));
    if (changes.length)
      await saveInstanceChanges({
        kind: "setInstanceStates",
        instanceId,
        files: changes,
      });
  }
  function setFilteredStates(enabled: boolean) {
    resetStateSaveIssue();
    desiredStates = {
      ...desiredStates,
      ...Object.fromEntries(stateMatches.map((f) => [f.path, enabled])),
    };
  }
  async function saveInstanceInfo() {
    const instance = clone(form),
      previous = data.instances.find((i) => i.id === instance.id);
    // 新登记或更换游戏目录使用默认 mods；保留旧登记的历史路径。
    if (!previous || previous.directory !== instance.directory)
      instance.modsDirectory = "";
    await saveInstanceChanges({ kind: "saveInstance", instance, importMods });
  }
  async function saveInstanceChanges(
    intent: Extract<LibraryIntent, { kind: "saveInstance" | "setInstanceStates" }>,
  ) {
    await perform(async () => {
      const plan = await operations.stage(intent);
      const acceptedWarnings =
        intent.kind === "setInstanceStates" &&
        acceptStateWarnings &&
        stateSaveIssue?.canOverride
          ? stateSaveIssue.messages
          : [];
      if (
        plan.blockers.length ||
        plan.compatibility.some((issue) => !acceptedWarnings.includes(issue))
      ) {
        operations.clear();
        const messages = [
          ...plan.excluded,
          ...plan.blockers,
          ...plan.compatibility,
        ];
        if (intent.kind === "saveInstance") throw new Error(messages.join("\n"));
        stateSaveIssue = { messages, canOverride: !plan.blockers.length };
        acceptStateWarnings = false;
        return;
      }
      operations.force = plan.compatibility.length > 0;
      await commitPreview({ notices: plan.notices });
    });
  }
  function bulkGroup(enabled: boolean) {
    groupEditor.draft = {
      ...draft,
      entries: draft.entries.map((e) =>
        groupSelected.includes(e.fileId) ? { ...e, enabled } : e,
      ),
    };
  }
  function openApplyGroup() {
    groupTarget = "";
    groupApplyMode = "append";
    openDialog("applyGroup");
  }
  async function applyGroup() {
    if (
      !groupId ||
      !data.instances.some((instance) => instance.id === groupTarget)
    )
      return;
    await propose({
      kind: "apply",
      instanceId: groupTarget,
      groupId,
      fileIds: [],
      mode: groupApplyMode,
    });
  }
  function openInstanceDeletion(instance: ManagedInstance) {
    deletingInstance = clone(instance);
    instanceDeletionError = "";
    instanceDeletionOpen = true;
  }
  async function removeInstance(complete: boolean) {
    const instance = deletingInstance;
    if (!instance) return;
    const intent: LibraryIntent = complete
      ? {
          kind: "deleteInstance",
          id: instance.id,
          directory: instance.directory,
        }
      : { kind: "removeInstance", id: instance.id };
    await perform(async () => {
      instanceDeletionError = "";
      appendFlow = false;
      try {
        const plan = await operations.stage(intent);
        if (plan.blockers.length) {
          instanceDeletionError = plan.blockers.join("\n");
          operations.clear();
          return;
        }
      } catch (cause) {
        instanceDeletionError = formatError(cause);
        operations.clear();
        return;
      }
      instanceDeletionOpen = false;
      await commitPreview();
    });
  }
  async function instanceAction(action: InstanceActionKind) {
    await propose({
      kind: "instanceAction",
      instanceId,
      paths: selectedPaths,
      action,
      targetId: targetInstance || null,
      groupName: groupName || null,
      groupEnvironment: action === "group" ? clone(groupEnvironment) : null,
    });
  }
  function selectInstance(id: string) {
    instanceId = id;
    form = clone(data.instances.find((i) => i.id === id)!);
    importMods = false;
    selectedPaths = [];
    libraryBrowser.search = "";
    libraryBrowser.page = 0;
    openPanel("instance");
    void loadInstance(id);
  }
  function editInstance(create: boolean) {
    form = create ? emptyInstance() : clone(currentInstance!);
    if (create) {
      instanceId = "";
      browser.close(true);
    }
    importMods = false;
    openPanel("instance");
  }
  async function pickDirectory(field: "game" | "library") {
    await perform(async () => {
      const [path] = await manager.pick(true);
      if (!path) return;
      {
        form.directory = path;
        form.modsDirectory = path + "\\mods";
        if (!form.name) form.name = path.split(/[\\/]/).at(-1) || "游戏实例";
        form.environment = await manager.detect(path);
      }
    });
  }
  async function detect() {
    await perform(async () => {
      form.environment = await manager.detect(form.directory);
    });
  }
</script>

<svelte:window onkeydown={handleEscape} />

{#snippet modalWindowTitlebar()}<TitleBar section={titles[section]} />{/snippet}
<div class="manager-shell">
  <TitleBar />
  <aside class="navigation">
    <nav aria-label="主要导航">
      {#each Object.keys(titles) as entry (entry)}
        {@const key = entry as keyof typeof titles}
        {@const count =
          key === "library"
            ? data.files.length
            : key === "groups"
              ? data.groups.length
              : key === "instances"
                ? data.instances.length
                : null}
        <button
          class:active={section === key}
          aria-current={section === key ? "page" : undefined}
          disabled={busy || migrationBlocked || packExportCommitting}
          onclick={() => navigate(key)}
        >
          <svg viewBox="0 0 20 20" aria-hidden="true"
            ><path d={navigationPaths[key]} /></svg
          >
          <span class="nav-label">{titles[key]}</span>
          {#if count !== null}<span class="nav-count">{count}</span>{/if}
        </button>
      {/each}
    </nav>
  </aside>
  <main>
    <div class="overview" data-motion-page bind:this={overview} inert={panel !== ""}>
      <header class="page-header">
        <h1>{titles[section]}</h1>
        {#if section !== "modpacks" && section !== "settings"}
          <button class="refresh-button" aria-busy={refreshing} disabled={busy} onclick={refresh}>
            <svg viewBox="0 0 20 20" aria-hidden="true"
              ><path d="M16 8a6 6 0 1 0 .3 4M16 4v4h-4" /></svg
            >
            {busy ? "处理中…" : "刷新"}
          </button>
        {/if}
      </header>
      {@render notices()}
      {#if section === "library"}
        <LibraryPage
          {busy}
          model={libraryBrowser}
          tags={data.tags}
          {propose}
          {startOnline}
          {pagination}
          onimport={() => openDialog("import")}
          onreplace={(id) => {
            replacementId = id;
            openDialog("replace");
          }}
        />
      {:else if section === "groups"}
        <div class="toolbar">
          <button class="primary" disabled={busy} onclick={newGroup}
            >新建 Mod 组</button
          >
          <Dropdown
            label="排序"
            inline
            bind:value={libraryBrowser.sort}
            options={[
              { value: "name", label: "名称" },
              { value: "version", label: "文件数量" },
            ]}
          />
        </div>
        <section class="file-panel entity-list" aria-label="Mod 组列表">
          {#each data.groups
            .slice()
            .sort((a, b) => libraryBrowser.sort === "version" ? a.entries.length - b.entries.length : compareNames(a.name, b.name)) as g (g.id)}
            <div class="entity-item" animate:rearrange>
              <button
                class="entity-row"
                disabled={busy}
                onclick={() => chooseGroup(g.id)}
              >
                <span class="entity-heading"
                  ><strong>{g.name}</strong><span
                    >{g.loader === "unknown"
                      ? "加载器未声明"
                      : loaderNames[g.loader]} · MC {g.minecraftVersion ||
                      "未声明"} · {g.entries.length} 个模组</span
                  ></span
                >
                {#if g.note}<span
                    class="entity-description"
                    use:tooltip={g.note}>{g.note}</span
                  >{/if}
              </button>
              <div class="entity-actions">
                <ActionIcon
                  action="edit"
                  label={`修改 ${g.name} 的模组`}
                  disabled={busy}
                  onclick={() => quickEditGroup(g.id)}
                />
                <ActionIcon
                  action="copy"
                  label={`复制 ${g.name}`}
                  disabled={busy}
                  onclick={() => openCopyGroup(g)}
                />
                <ActionIcon
                  action="delete"
                  label={`删除 ${g.name}`}
                  disabled={busy}
                  onclick={() => propose({ kind: "deleteGroup", id: g.id })}
                />
              </div>
            </div>
          {/each}{#if !data.groups.length}<p class="empty">
              尚无 Mod 组，创建一个组合开始整理。
            </p>{/if}
        </section>
      {:else if section === "instances"}
        <div class="toolbar">
          <button
            class="primary"
            disabled={busy}
            onclick={() => editInstance(true)}>添加实例</button
          >
          <button disabled={busy} onclick={() => (rootManagerOpen = true)}
            >添加游戏目录</button
          >
          <span class="spacer"></span>
          <Dropdown
            label="视图"
            inline
            bind:value={instanceView}
            options={[
              { value: "roots", label: "按游戏目录聚合" },
              { value: "all", label: "全部实例" },
            ]}
          />
        </div>
        <section class="file-panel entity-list" aria-label="游戏实例列表">
          {#if instanceView === "roots"}
            {#each gameRoots as root (root.id)}
              <button
                class="root-heading"
                aria-expanded={expandedRoots.includes(root.id)}
                onclick={() =>
                  (expandedRoots = expandedRoots.includes(root.id)
                    ? expandedRoots.filter((id) => id !== root.id)
                    : [...expandedRoots, root.id])}
              >
                <span class="root-heading-line"
                  ><span aria-hidden="true"
                    >{expandedRoots.includes(root.id) ? "−" : "+"}</span
                  ><strong class="mono" use:tooltip={root.directory}
                    >{root.directory}</strong
                  ><small
                    >{root.instanceIds.length} 个实例 · {root.isolated
                      ? "版本隔离"
                      : "共用 mods"}</small
                  ></span
                >
              </button>
              {#if expandedRoots.includes(root.id)}
                <div class="root-instances" transition:expand>
                  {#each sortedInstances.filter((i) => root.instanceIds.includes(i.id)) as i (i.id)}{@render instanceRow(
                    i,
                  )}{/each}
                  {#if !root.instanceIds.length}<p class="empty">
                    此目录暂无已登记实例，可在游戏目录管理中重新扫描。
                  </p>{/if}
                </div>
              {/if}
            {/each}
            {#if sortedInstances.some((i) => !groupedIds.has(i.id))}
              {#if gameRoots.length}<h2 class="ungrouped-heading">
                  单独添加的实例
                </h2>{/if}
              {#each sortedInstances.filter((i) => !groupedIds.has(i.id)) as i}{@render instanceRow(
                  i,
                )}{/each}
            {/if}
          {:else}
            {#each sortedInstances as i}{@render instanceRow(i)}{/each}
          {/if}
          {#if !data.instances.length && !gameRoots.length}<p class="empty">
              尚未接入实例。可单独添加实例，或添加游戏根目录发现版本。
            </p>{/if}
        </section>
      {:else if section === "settings"}
        <SettingsPage
          {busy}
          {libraryPath}
          {residuals}
          {propose}
          onmessage={(value) => (message = value)}
        />
      {/if}
      {#if section === "modpacks" || keepPackImport}
        <div class="pack-slot" hidden={section !== "modpacks"}>
          <ModpackPage
            bind:this={packPage}
            catalog={data}
            initialGroup={packGroup}
            session={packSession}
            active={section === "modpacks"}
          />
        </div>
      {/if}
    </div>
    {#if panel === "group"}
      <section
        class="detail-view"
        aria-label="Mod 组详细编辑"
        transition:panelTransition
      >
        <header class="detail-heading">
          <h2 tabindex="-1" use:focusPanel>
            {draft.id ? draft.name : "新建 Mod 组"}
          </h2>
          <button aria-label="退出详细编辑" onclick={closePanel}>退出 ×</button>
        </header>
        <div class="detail-content">
          {@render notices()}
          {#if groupSaveMessage}
            <div
              class="banner motion-appear"
              class:error={groupSaveMessage.failed}
              role={groupSaveMessage.failed ? "alert" : "status"}
            >
              {groupSaveMessage.text}
              <button onclick={() => (groupSaveMessage = null)} aria-label="关闭提示">×</button>
            </div>
          {/if}
          <GroupDetails
            editor={groupEditor}
            model={libraryBrowser}
            tags={data.tags}
            {currentGroup}
            {busy}
            onsave={saveGroup}
            onexport={() => navigate("modpacks", groupId)}
            onmembers={editMembers}
            onbulk={bulkGroup}
            onapply={openApplyGroup}
            ondelete={() => propose({ kind: "deleteGroup", id: groupId })}
            onrepair={(id) => {
              repairOld = id;
              repairNew = "";
              repairAll = false;
              openDialog("repair");
            }}
            oncopy={() => {
              if (currentGroup) openCopyGroup(currentGroup);
            }}
          />
        </div>
      </section>
    {:else if panel === "instance"}
      <section
        class="detail-view"
        aria-label="游戏实例详细编辑"
        inert={!!editing}
        class:behind-editor={!!editing}
        transition:panelTransition
        onintroend={() => {
          if (panel === "instance") instanceListReady = true;
        }}
      >
        <header class="detail-heading">
          <h2 tabindex="-1" use:focusPanel>
            {form.id ? form.name : "添加游戏实例"}
          </h2>
          {#if form.id}<button
              disabled={busy || filesLoading}
              onclick={() => loadInstance(instanceId, true)}>刷新模组</button
            >{/if}<button aria-label="退出详细编辑" onclick={closePanel}
            >退出 ×</button
          >
        </header>
        <div class="detail-content">
          {@render notices()}
          <InstanceDetails
            bind:form
            bind:importMods
            bind:selectedPaths
            {currentInstance}
            {browser}
            listReady={instanceListReady}
            model={libraryBrowser}
            tags={data.tags}
            instanceCount={data.instances.length}
            groupCount={data.groups.length}
            {busy}
            actions={{
              pickDirectory: () => pickDirectory("game"),
              detect,
              save: saveInstanceInfo,
              remove: () => {
                if (currentInstance) openInstanceDeletion(currentInstance);
              },
              openFolder: (mods) =>
                perform(() => manager.open(instanceId, mods)),
              records: () => (recordsOpen = true),
              migrate: () => (migrationSource = currentInstance || null),
              editStates: editInstanceStates,
              appendLibrary: pickLibraryFiles,
              appendGroup: () => {
                appendGroupId = data.groups[0]?.id || "";
                openDialog("appendGroup");
              },
              importExternal: () => openDialog("instanceImport"),
              fileAction: instanceAction,
              createGroup: () => {
                groupName = currentInstance?.name || "实例组";
                groupEnvironment = clone(currentInstance!.environment);
                openDialog("instanceGroup");
              },
              copy: () => {
                targetInstance =
                  data.instances.find((i) => i.id !== instanceId)?.id || "";
                openDialog("copyInstance");
              },
              enrich: () =>
                startOnline({
                  kind: "enrich",
                  instanceId,
                  files: selectedPaths,
                  refresh: true,
                }),
              editConfig: openConfig,
            }}
          />
        </div>
      </section>
    {/if}
    {#if editing}
      <section class="detail-view config-workspace" aria-label="模组配置编辑器" transition:panelTransition>
        {#key editing}
          <ConfigEditor bind:this={editor} instance={editing.instance} file={editing.file} initialMod={editing.modId} onclose={closeConfig}/>
        {/key}
      </section>
    {/if}
  </main>
  {#if keepPackImport && section !== "modpacks"}
    {@const view = packSession.view}
    {@const totalBytes = view?.download ? view.download.totalBytes : view?.totalBytes}
    <button
      class="background-pack motion-appear"
      type="button"
      aria-label="返回整合包导入"
      disabled={busy || migrationBlocked}
      onclick={() => navigate("modpacks")}
    >
      <strong>{packSession.plan?.metadata.name || "整合包导入"}</strong>
      <span class="background-pack-phase">
        {view?.question ? "等待处理" : view?.phase || "准备导入"}
        {#if view?.totalFiles}<span>{view.completedFiles} / {view.totalFiles} 个文件</span>{/if}
      </span>
      {#if totalBytes}
        <progress aria-label={view?.download ? "总下载进度" : "当前步骤进度"} max={totalBytes} value={view?.download?.doneBytes ?? view?.doneBytes ?? 0}></progress>
      {:else if packSession.running && !view?.question && view?.state !== "cancelling"}
        <progress aria-label="导入正在进行"></progress>
      {/if}
    </button>
  {/if}
</div>

{#snippet notices()}
  {#if error}
    <div class="banner error motion-appear" role="alert">
      {error}
      <button onclick={() => (error = "")} aria-label="关闭错误">×</button>
    </div>
  {/if}
  {#if message}
    <div class="banner motion-appear" role="status">
      {message}
      <button onclick={() => (message = "")} aria-label="关闭提示">×</button>
    </div>
  {/if}
  {#if residuals.length}
    <div class="banner warning">
      有尚未清理的执行材料，请先核对异常操作。位置见设置；不要把它们当作普通缓存删除。
    </div>
  {/if}
{/snippet}

{#snippet pagination()}
  {#if pageCount > 1}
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
  {/if}
{/snippet}

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={operations.open}
  title={deletingGroup
    ? "删除 Mod 组"
    : importingPreview
      ? "导入冲突"
      : appendFlow
        ? "追加检查结果"
        : "操作预览"}
  {busy}
>
  {#if preview && deletingGroup}
    <p>删除「{deletingGroup.name}」会永久移除该 Mod 组及其配置，无法撤销。</p>
    <p>模组库中的文件和已应用此组的游戏实例保持原状。</p>
    <div class="dialog-actions">
      <!-- svelte-ignore a11y_autofocus (删除确认默认聚焦取消。) -->
      <button
        class="primary"
        autofocus
        disabled={busy}
        onclick={() => (operations.open = false)}>取消</button
      >
      <button class="danger" disabled={busy} onclick={execute}>删除组</button>
    </div>
  {:else if preview}
    {#if importingPreview}<p>
        部分文件无法直接导入，请查看以下冲突。继续时会跳过已注明的冲突文件。
      </p>{:else}
      <p>以下是本次操作的全部影响。成功后不提供撤销或历史恢复。</p>
      <ul class="change-list">
        {#each preview.changes as change}
          <li>{change}</li>
        {/each}
      </ul>
    {/if}
    {#if preview.excluded?.length}
      <section class="excluded-instances" aria-label="已排除的实例">
        <strong>以下实例未添加</strong>
        <ul>
          {#each preview.excluded as item}<li>{item}</li>{/each}
        </ul>
      </section>
    {/if}
    {#each importingPreview ? preview.skippedItems.map((item) => item.message) : preview.notices as notice}
      <p class="notice">{notice}</p>
    {/each}{#if preview.blockers.length}
      <div class="banner error">
        <strong>必须先处理，不能强制继续</strong>
        <ul>
          {#each preview.blockers as blocker}
            <li>{blocker}</li>
          {/each}
        </ul>
      </div>
    {/if}{#if preview.compatibility.length}
      <div class="banner warning">
        <strong>声明兼容性问题</strong>
        <ul>
          {#each preview.compatibility as item}
            <li>{item}</li>
          {/each}
        </ul>
        {#if !appendFlow}<label class="check"
            ><input
              type="checkbox"
              bind:checked={operations.force}
            />我已了解兼容性问题，明确强制继续</label
          >{/if}
      </div>
    {/if}
    <p class="muted">声明检查无法保证排除所有运行冲突。</p>
    <div class="dialog-actions">
      <button disabled={busy} onclick={() => (operations.open = false)}
        >取消</button
      >
      <button
        class="primary"
        disabled={busy ||
          blocked ||
          (preview.compatibility.length > 0 && !force && !appendFlow)}
        onclick={() => {
          if (appendFlow) force = true;
          void execute();
        }}>{busy ? "正在执行…" : appendFlow ? "继续追加" : "确认执行"}</button
      >
    </div>
  {/if}
</Modal>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={dialogOpen}
  title={dialog === "applyGroup"
    ? "应用组"
    : dialog === "appendGroup"
      ? "选择追加的 Mod 组"
      : dialog === "copyInstance"
        ? "复制到实例"
        : dialog === "instance"
          ? "实例信息"
          : dialog === "repair"
            ? "修复库引用"
            : dialog === "addGroup"
              ? "加入 Mod 组"
              : dialog === "copyGroup"
                ? "复制组"
                : dialog === "instanceGroup"
                  ? "从实例创建组"
                  : dialog === "replace"
                    ? "替换库内文件"
                    : "导入模组"}
  {busy}
>
  {#if dialog === "repair"}
    <Dropdown
      label="替代库文件"
      bind:value={repairNew}
      searchable
      placeholder="选择有效文件"
      options={data.files
        .filter((f) => !f.missing)
        .map((file) => ({
          value: file.id,
          label: label(file),
          description: `${versions(file)} · ${file.name}`,
        }))}
    />
    <label class="check">
      <input
        type="checkbox"
        bind:checked={repairAll}
      />修复引用同一文件的全部相关组</label
    >
    <p>保留原启用状态；仍需满足同组同 ID 只能一个文件。</p>
    <button
      disabled={busy || !repairNew}
      onclick={() =>
        propose({
          kind: "repair",
          oldId: repairOld,
          newId: repairNew,
          groupId: repairAll ? null : groupId,
        })}>预览修复</button
    >
  {:else if dialog === "applyGroup"}
    <Dropdown
      label="目标实例"
      bind:value={groupTarget}
      options={instanceOptions}
      searchable
      placeholder="选择目标实例"
      searchPlaceholder="搜索实例名称或目录…"
    />
    <fieldset class="operation-options">
      <legend>操作模式</legend>
      <label class="operation-option"
        ><input type="radio" name="group-apply-mode" bind:group={groupApplyMode} value="append" />
        <span
          ><strong>追加</strong><small
            >将组内模组加入目标实例，保留其他模组。</small
          ></span
        >
      </label>
      <label class="operation-option"
        ><input type="radio" name="group-apply-mode" bind:group={groupApplyMode} value="switch" />
        <span
          ><strong>完整切换</strong><small
            >将受管理模组调整为组内组合及启用状态。</small
          ></span
        >
      </label>
    </fieldset>
    <small>应用使用已保存的 Mod 组。</small>
    <div class="dialog-actions">
      <button disabled={busy} onclick={() => (dialogOpen = false)}>取消</button>
      <button
        class="primary"
        disabled={busy || !groupTarget}
        onclick={applyGroup}>下一步</button
      >
    </div>
  {:else if dialog === "appendGroup"}
    <p>
      选择追加到「{currentInstance?.name}」的 Mod
      组，使用该组已保存的组合与启用状态。
    </p>
    <Dropdown
      label="Mod 组"
      bind:value={appendGroupId}
      searchable
      placeholder="选择 Mod 组"
      options={data.groups.map((g) => ({
        value: g.id,
        label: g.name,
        description: `${loaderNames[g.loader]} · MC ${g.minecraftVersion || "未声明"} · ${g.entries.length} 个模组`,
      }))}
    />
    <button
      disabled={busy || !appendGroupId}
      onclick={() =>
        propose({
          kind: "apply",
          instanceId,
          groupId: appendGroupId,
          fileIds: [],
          mode: "append",
        })}>下一步</button
    >
  {:else if dialog === "copyInstance"}
    <p>
      将选中的 {selectedPaths.length} 个模组复制到目标实例，保留当前实例文件。
    </p>
    <Dropdown
      label="目标实例"
      bind:value={targetInstance}
      searchable
      placeholder="选择目标实例"
      searchPlaceholder="搜索实例名称或目录…"
      options={instanceOptions.filter((option) => option.value !== instanceId)}
    />
    <button
      disabled={busy || !targetInstance}
      onclick={() =>
        startOnline({
          kind: "copy",
          sourceId: instanceId,
          targetId: targetInstance,
          paths: selectedPaths,
        })}>下一步</button
    >
  {:else if dialog === "copyGroup" || dialog === "instanceGroup"}
    <label>新组名称<input bind:value={groupName} /> </label>
    <div class="form-grid">
      <Dropdown
        label="加载器"
        bind:value={groupEnvironment.loader}
        options={groupLoaders}
      /><MinecraftVersionSelect
        bind:value={groupEnvironment.minecraftVersion}
      />
    </div>
    <button
      disabled={busy ||
        !groupName.trim() ||
        !["fabric", "forge", "neoForge"].includes(groupEnvironment.loader) ||
        !groupEnvironment.minecraftVersion?.trim()}
      onclick={() =>
        dialog === "copyGroup" ? createCopiedGroup() : instanceAction("group")}
      >创建组</button
    >
  {:else}
    <p>
      {dialog === "replace"
        ? "显式替换会影响引用该库文件的组，实例副本不更新。请选择一个 JAR。"
        : "文件先复制入库；相同内容复用，同版本不同内容跳过并汇总。"}
    </p>
    <label
      >文件路径（每行一个）<textarea rows="6" bind:value={inputPaths}
      ></textarea>
    </label>
    <div class="dialog-actions">
      <button disabled={busy} onclick={pickFiles}>选择文件</button>
      <button
        class="primary"
        disabled={busy || !inputPaths.trim()}
        onclick={() =>
          dialog === "replace"
            ? propose({
                kind: "replaceFile",
                id: replacementId,
                path: inputPaths.trim(),
              })
            : importFiles()}
        >{dialog === "replace" ? "预览影响" : "确认导入"}</button
      >
    </div>
  {/if}
</Modal>

<Modal
  bind:open={instanceDeletionOpen}
  title="删除实例"
  {busy}
  windowTitlebar={modalWindowTitlebar}
>
  {#if deletingInstance}
    <p>
      彻底删除「{deletingInstance.name}」会永久删除以下目录及其中的文件，无法撤销。
    </p>
    <p class="mono">{deletingInstance.directory}</p>
    <p>选择“解除管理”可保留游戏文件。彻底删除只处理所列目录。</p>
    {#if instanceDeletionError}<p class="banner error" role="alert">
        {instanceDeletionError}
      </p>{/if}
    <div class="dialog-actions">
      <!-- svelte-ignore a11y_autofocus (删除确认默认聚焦安全选项。) -->
      <button
        class="primary"
        autofocus
        disabled={busy}
        onclick={() => (instanceDeletionOpen = false)}>取消</button
      >
      <button disabled={busy} onclick={() => removeInstance(false)}
        >解除管理</button
      >
      <button
        class="danger"
        disabled={busy}
        onclick={() => removeInstance(true)}>彻底删除</button
      >
    </div>
  {/if}
</Modal>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={memberPicker}
  title={pickerMode === "group"
    ? `修改「${draft.name}」包含的模组`
    : "从模组库追加"}
  {busy}
>
  <p>
    {pickerMode === "group"
      ? "勾选具体版本或取消勾选；更新草稿后点击“保存组”生效。"
      : "选择需要追加到当前实例的具体文件。"}
  </p>
  <label
    >搜索库内模组<input
      bind:value={memberSearch}
      oninput={() => (memberPage = 0)}
      placeholder="名称、模组 ID 或文件名"
    /></label
  >
  {#if memberError}<p class="banner error" role="alert">{memberError}</p>{/if}
  <div class="member-files">
    {#each memberMatches.slice(memberPage * 50, memberPage * 50 + 50) as f}
      <label class="file-row check"
        ><input
          type="checkbox"
          checked={memberIds.includes(f.id)}
          onchange={() => toggleMember(f.id)}
        /><ModFileInfo file={f} tags={data.tags} /><ModVersions
          file={f}
        /></label
      >
    {/each}{#if !memberMatches.length}<p class="empty">
        没有匹配的库文件。
      </p>{/if}
  </div>
  <div class="pagination">
    <span>已选 {memberIds.length} 个文件</span><button
      onclick={() => (memberIds = [])}>清空选择</button
    >

    <span class="spacer"></span>
    <button disabled={!memberPage} onclick={() => memberPage--}>上一页</button
    ><span
      >{memberPage + 1} / {Math.max(
        1,
        Math.ceil(memberMatches.length / 50),
      )}</span
    ><button
      disabled={(memberPage + 1) * 50 >= memberMatches.length}
      onclick={() => memberPage++}>下一页</button
    >
  </div>
  {#if pickerMode === "group"}
    <label class="check"
      ><input
        type="checkbox"
        bind:checked={replaceGroupConflicts}
      />以新选版本替换组内相同 ID 的旧版本</label
    >
  {/if}
  <div class="dialog-actions">
    <button onclick={() => (memberPicker = false)}>取消</button><button
      class="primary"
      onclick={confirmMembers}
      >{pickerMode === "group" ? "更新组内选择" : "下一步"}</button
    >
  </div>
</Modal>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={statePicker}
  title={`修改「${currentInstance?.name || ""}」的模组启用状态`}
  {busy}
>
  <p>
    勾选表示启用，取消勾选表示禁用，不删除文件。所有状态变化将在同一次操作中提交。
  </p>
  <label
    >搜索模组<input
      bind:value={stateSearch}
      oninput={() => (statePage = 0)}
      placeholder="名称、模组 ID 或文件名"
    /></label
  >
  <div class="selection-bar">
    <button disabled={busy} onclick={() => setFilteredStates(true)}>启用筛选结果</button><button
      disabled={busy}
      onclick={() => setFilteredStates(false)}>禁用筛选结果</button
    ><span>已修改 {stateChanges.length} 项</span>
  </div>
  <div class="member-files instance-state-files">
    {#each stateMatches.slice(statePage * 50, statePage * 50 + 50) as f}<label
        class="file-row check"
        ><input
          type="checkbox"
          aria-label={`启用 ${label(f)}`}
          checked={desiredStates[f.path]}
          disabled={busy}
          onchange={(e) => {
            resetStateSaveIssue();
            desiredStates[f.path] = e.currentTarget.checked;
          }}
        /><ModFileInfo file={f} tags={data.tags} /><ModVersions file={f} /><span
          class="badge">{desiredStates[f.path] ? "启用" : "禁用"}</span
        ></label
      >{/each}{#if !stateMatches.length}<p class="empty">
        没有匹配的实例模组。
      </p>{/if}
  </div>
  <div class="pagination">
    <button disabled={!statePage} onclick={() => statePage--}>上一页</button
    ><span
      >{statePage + 1} / {Math.max(
        1,
        Math.ceil(stateMatches.length / 50),
      )}</span
    ><button
      disabled={(statePage + 1) * 50 >= stateMatches.length}
      onclick={() => statePage++}>下一页</button
    >
  </div>
  {#if stateSaveIssue}
    <div
      class="banner"
      class:warning={stateSaveIssue.canOverride}
      class:error={!stateSaveIssue.canOverride}
      role="alert"
    >
      {stateSaveIssue.messages.join("\n")}
    </div>
    {#if stateSaveIssue.canOverride}
      <label class="check">
        <input type="checkbox" disabled={busy} bind:checked={acceptStateWarnings} />
        忽略以上兼容性警告
      </label>
    {/if}
  {/if}
  <div class="dialog-actions">
    <button disabled={busy} onclick={() => (statePicker = false)}>取消</button><button
      class="primary"
      disabled={busy ||
        !stateChanges.length ||
        (stateSaveIssue?.canOverride && !acceptStateWarnings)}
      onclick={saveInstanceStates}>保存</button
    >
  </div>
</Modal>

{#snippet instanceRow(i: ManagedInstance)}
  <div class="entity-item">
    <button
      class="entity-row"
      disabled={busy}
      onclick={() => selectInstance(i.id)}
    >
      <span class="entity-heading"
        ><strong>{i.name}</strong><span
          class={`mod-tag tag-${i.environment.loader}`}
          >{loaderNames[i.environment.loader]}</span
        ><span
          >MC {i.environment.minecraftVersion || "未知"} · {counts[i.id] ===
          undefined
            ? "正在统计…"
            : counts[i.id] === null
              ? "数量不可用"
              : `${counts[i.id]} 个模组`}</span
        ></span
      >
      <span class="entity-description mono" use:tooltip={i.directory}
        >{i.directory}</span
      >
    </button>
    <div class="entity-actions">
      <ActionIcon
        action="folder"
        label={`打开 ${i.name} 的游戏文件夹`}
        disabled={busy}
        onclick={() => perform(() => manager.open(i.id, false))}
      />
      <ActionIcon
        action="delete"
        label={`删除实例 ${i.name}`}
        disabled={busy}
        onclick={() => openInstanceDeletion(i)}
      />
    </div>
  </div>
{/snippet}

<Modal
  bind:open={rootManagerOpen}
  title="游戏目录管理"
  {busy}
  windowTitlebar={modalWindowTitlebar}
>
  <p>
    添加 Minecraft 根目录（例如 .minecraft），扫描其 versions
    下的版本。仅在添加确认或主动重新扫描时读取，不持续监听。
  </p>
  <section class="root-management-list" aria-label="已登记游戏目录">
    {#each gameRoots as root}
      <article class="root-management-row">
        <div class="grow">
          <strong class="mono">{root.directory}</strong><small
            >{root.instanceIds.length} 个实例 · {root.isolated
              ? "版本隔离"
              : "共用根目录 mods"}</small
          >
        </div>
        <button
          disabled={busy}
          onclick={() => manageRoot({ kind: "scanGameRoot", id: root.id })}
          >重新扫描</button
        >
        <button
          class="danger"
          disabled={busy}
          onclick={() => manageRoot({ kind: "removeGameRoot", id: root.id })}
          >移除目录</button
        >
      </article>
    {/each}
    {#if !gameRoots.length}<p class="empty">尚未添加游戏目录。</p>{/if}
  </section>
  <label
    >游戏根目录<input
      bind:value={rootPath}
      placeholder="选择 .minecraft 所在的游戏根目录"
    /></label
  >
  <div>
    <button disabled={busy} onclick={pickGameRoot}>选择游戏目录</button>
  </div>
  <Dropdown
    label="新发现实例的模组目录"
    bind:value={rootIsolated}
    options={[
      { value: true, label: "版本隔离：versions/版本名/mods" },
      { value: false, label: "共用根目录 mods" },
    ]}
  />
  <small
    >已有单独登记的实例自动归组，保留已登记信息。移除游戏目录会同时解除其下实例的管理，但不会删除游戏文件。</small
  >
  <div class="dialog-actions">
    <button
      class="primary"
      disabled={busy || !rootPath.trim()}
      onclick={() =>
        manageRoot({
          kind: "addGameRoot",
          path: rootPath.trim(),
          isolated: rootIsolated,
        })}>扫描并预览</button
    >
  </div>
</Modal>

<OnlinePanel
  bind:open={onlineOpen}
  request={onlineRequest}
  onchanged={onlineChanged}
/>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={failureOpen}
  title="操作失败"
  ><p class="banner error" role="alert">{failureMessage}</p>
  <button onclick={() => (failureOpen = false)}>知道了</button></Modal
>

<Toasts />
{#if migrationSource}
  <MigrationPanel
    source={migrationSource}
    catalog={data}
    bind:blocked={migrationBlocked}
    onclose={() => (migrationSource = null)}
    onchanged={onlineChanged}
  />
{/if}
{#if recordsOpen && currentInstance}<OperationRecord
    instance={currentInstance}
    onclose={() => (recordsOpen = false)}
  />{/if}
