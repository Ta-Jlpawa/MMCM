<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { tr } from "../i18n";
  import InstanceDetails from "./InstanceDetails.svelte";
  import ConfigEditor from "./ConfigEditor.svelte";
  import GroupDetails from "./GroupDetails.svelte";
  import Dropdown from "../components/Dropdown.svelte";
  import ActionIcon, { refreshPath } from "../components/ActionIcon.svelte";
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
  import { Selection } from "../components/selection.svelte";
  import SelectionBar from "../components/SelectionBar.svelte";
  import SelectionMenu from "../components/SelectionMenu.svelte";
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
    error = $state("");
  const selection = new Selection();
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
  let pendingPaths = $state<string[]>([]);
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
    selection.cancel(false);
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
  const memberFiles = $derived(memberMatches.slice(memberPage * 50, memberPage * 50 + 50));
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
  const keepPackTask = $derived(
    !!packSession.plan && (packSession.running || !!packSession.view || !!(packSession.taskName && packSession.error)),
  );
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
  const loaderNames: Record<string, string> = $derived({
    vanilla: tr("common.vanilla"),
    fabric: "Fabric",
    forge: "Forge",
    neoForge: "NeoForge",
    unknown: tr("common.unknown"),
  });
  const titles = $derived({
    library: tr("navigation.library"),
    groups: tr("navigation.groups"),
    instances: tr("navigation.instances"),
    modpacks: tr("navigation.modpacks"),
    settings: tr("navigation.settings"),
  });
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
  function openPanel(kind: typeof panel) {
    finishPageMotion();
    groupDetailVisit++;
    panelOrigin = document.activeElement as HTMLElement;
    if (kind === "instance" && panel !== kind) instanceListReady = false;
    panel = kind;
  }
  async function closePanel() {
    if (migrationBlocked) return;
    groupDetailVisit++;
    selection.cancel(false);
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
      (!panel && !selection.operation) ||
      event.defaultPrevented ||
      event.repeat ||
      event.isComposing ||
      event.keyCode === 229 ||
      document.querySelector("dialog:modal, .motion-popover:popover-open")
    )
      return;
    event.preventDefault();
    if (selection.operation) {
      selection.cancel();
      return;
    }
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
      notify(() => tr("operations.deletingTheInstancePleaseWait"), "warning"),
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
      if (pendingPaths.length || selection.ids.length) {
        const present = new Set(result.map((file) => file.path));
        pendingPaths = pendingPaths.filter(path => present.has(path));
        selection.ids = selection.ids.filter(path => present.has(path));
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
      if (groupSaveVisit === undefined || groupSaveVisit === groupDetailVisit) {
        failureMessage = formatError(e);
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
    if (section === "library" && selection.ids.length) {
      const present = new Set(data.files.map(file => file.id));
      selection.ids = selection.ids.filter(id => present.has(id));
    }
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
    if (panel === "instance" && form.id) {
      const saved = data.instances.find((i) => i.id === form.id);
      if (saved) {
        form = clone(saved);
      } else {
        selection.cancel(false);
        panel = "";
      }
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
    if (migrationBlocked) return;
    if (editing) {
      editor?.requestExit(() => navigate(next, exportGroup));
      return;
    }
    const request = ++navigationRequest;
    if (next === section) {
      finishPageMotion();
      return;
    }
    if (section === "modpacks" && !keepPackTask && packPage && !packPage.leave()) return;
    if (next === "modpacks" && exportGroup && keepPackTask && packPage) {
      if (packSession.running) notify(() => tr("operations.waitForPackTask"));
      else {
        if (!packPage.leave()) return;
        await tick();
      }
    }
    if (request !== navigationRequest) return;
    const order = Object.keys(titles);
    const direction = order.indexOf(next) < order.indexOf(section) ? -1 : 1;
    await changePage(overview, direction, keepPackTask, () => {
      if (request !== navigationRequest) return;
      selection.cancel(false);
      packGroup = exportGroup;
      onlineOpen = false;
      recordsOpen = false;
      groupDetailVisit++;
      panel = "";
      browser.close();
      section = next;
      libraryBrowser.search = "";
      libraryBrowser.page = 0;
      pendingPaths = [];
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
        const notices = operations.preview?.notices ?? [];
        notify(() => [tr("operations.alreadyUpToDate"), ...notices.map(n => uiText(n))].join("\n"), "info");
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
    const feedback = () => [
      uiText(result.message, result.ui),
      ...(result.residualDirectory
        ? [tr("common.retainedAt", { path: result.residualDirectory })]
        : []),
      ...notices.map(line => uiText(line)),
      ...skipped.map(line => uiText(line)),
    ].join("\n");
    if (groupSaveVisit === undefined || groupSaveVisit === groupDetailVisit) {
      if (result.success) {
        notify(feedback, result.residualDirectory || skipped.length ? "warning" : "success");
      } else {
        failureMessage = feedback();
        failureOpen = true;
      }
    }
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
    pendingPaths = [];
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
      error = tr("operations.chooseAFileOrEnterA");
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
    groupName = tr("operations.copyLabel", { name: group.name });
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
    groupEditor.draft = { ...emptyGroup(), name: tr("common.newModGroup") };
    openPanel("group");
  }
  async function saveGroup() {
    const groupSaveVisit = groupDetailVisit;
    const group = clone(draft);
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
        memberError = tr("operations.selectAtLeastOneModFile");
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
          memberError = tr("operations.multipleVersionsOfSelectedKeepOne", { id: modId });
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
  function bulkGroup(enabled: boolean, ids: string[]) {
    const selected = new Set(ids);
    groupEditor.draft = {
      ...draft,
      entries: draft.entries.map((e) =>
        selected.has(e.fileId) ? { ...e, enabled } : e,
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
  async function instanceAction(action: InstanceActionKind, paths: string[]) {
    await propose({
      kind: "instanceAction",
      instanceId,
      paths,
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
    pendingPaths = [];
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
        if (!form.name) form.name = path.split(/[\\/]/).at(-1) || tr("navigation.instances");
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

{#snippet modalWindowTitlebar()}<TitleBar section={section === "instances" ? undefined : titles[section]} />{/snippet}
<div class="manager-shell">
  <TitleBar />
  <aside class="navigation">
    <nav aria-label={tr("operations.mainNavigation")}>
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
          disabled={busy || migrationBlocked}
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
  <main class:selecting={!!selection.operation}>
    <div class="overview" data-motion-page bind:this={overview} inert={panel !== ""}>
      {#if section === "library" && selection.operation}
        <SelectionBar {selection} {busy} />
      {/if}
      <header class="page-header">
        <h1>{titles[section]}</h1>
        {#if section !== "modpacks" && section !== "settings"}
          <button class="refresh-button" aria-busy={refreshing} disabled={busy} onclick={refresh}>
            <svg viewBox="0 0 20 20" aria-hidden="true"
              ><path d={refreshPath} /></svg
            >
            {busy ? tr("operations.working") : tr("common.refresh")}
          </button>
        {/if}
      </header>
      {@render notices()}
      {#if section === "library"}
        <LibraryPage
          {selection}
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
            >{tr("operations.newGroup")}</button
          >
          <Dropdown
            label={tr("common.sortBy")}
            inline
            bind:value={libraryBrowser.sort}
            options={[
              { value: "name", label: tr("common.name") },
              { value: "version", label: tr("operations.fileCount") },
            ]}
          />
        </div>
        <section class="file-panel entity-list" aria-label={tr("operations.modGroups")}>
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
                    >{tr("operations.mcMods", { loader: g.loader === "unknown"
                      ? tr("operations.noLoaderSpecified")
                      : loaderNames[g.loader], version: g.minecraftVersion ||
                      tr("common.notSpecified"), count: g.entries.length })}</span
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
                  label={tr("operations.editModsIn", { name: g.name })}
                  disabled={busy}
                  onclick={() => quickEditGroup(g.id)}
                />
                <ActionIcon
                  action="copy"
                  label={tr("operations.copy", { name: g.name })}
                  disabled={busy}
                  onclick={() => openCopyGroup(g)}
                />
                <ActionIcon
                  action="delete"
                  label={tr("operations.delete", { name: g.name })}
                  disabled={busy}
                  onclick={() => propose({ kind: "deleteGroup", id: g.id })}
                />
              </div>
            </div>
          {/each}{#if !data.groups.length}<p class="empty">
              {tr("operations.createAGroupToStartOrganizing")}
            </p>{/if}
        </section>
      {:else if section === "instances"}
        <div class="toolbar">
          <button
            class="primary"
            disabled={busy}
            onclick={() => editInstance(true)}>{tr("operations.addInstance")}</button
          >
          <button disabled={busy} onclick={() => (rootManagerOpen = true)}
            >{tr("operations.addGameFolder")}</button
          >
          <span class="spacer"></span>
          <Dropdown
            label={tr("common.view")}
            inline
            bind:value={instanceView}
            options={[
              { value: "roots", label: tr("operations.byGameFolder") },
              { value: "all", label: tr("operations.allInstances") },
            ]}
          />
        </div>
        <section class="file-panel entity-list" aria-label={tr("operations.gameInstances")}>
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
                    >{tr("operations.instances", { count: root.instanceIds.length, mode: root.isolated
                      ? tr("operations.isolated")
                      : tr("operations.sharedMods") })}</small
                  ></span
                >
              </button>
              {#if expandedRoots.includes(root.id)}
                <div class="root-instances" transition:expand>
                  {#each sortedInstances.filter((i) => root.instanceIds.includes(i.id)) as i (i.id)}{@render instanceRow(
                    i,
                  )}{/each}
                  {#if !root.instanceIds.length}<p class="empty">
                    {tr("operations.noRegisteredInstancesHereRescanIn")}
                  </p>{/if}
                </div>
              {/if}
            {/each}
            {#if sortedInstances.some((i) => !groupedIds.has(i.id))}
              {#if gameRoots.length}<h2 class="ungrouped-heading">
                  {tr("operations.individualInstances")}
                </h2>{/if}
              {#each sortedInstances.filter((i) => !groupedIds.has(i.id)) as i}{@render instanceRow(
                  i,
                )}{/each}
            {/if}
          {:else}
            {#each sortedInstances as i}{@render instanceRow(i)}{/each}
          {/if}
          {#if !data.instances.length && !gameRoots.length}<p class="empty">
              {tr("operations.addAnInstanceOrScanA")}
            </p>{/if}
        </section>
      {:else if section === "settings"}
        <SettingsPage
          {busy}
          {libraryPath}
          {residuals}
          {propose}
          onmessage={notify}
        />
      {/if}
      {#if section === "modpacks" || keepPackTask}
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
        aria-label={tr("operations.modGroupDetails")}
        transition:panelTransition
      >
        {#if selection.operation}
          <SelectionBar {selection} {busy} />
        {/if}
        <header class="detail-heading">
          <h2 tabindex="-1" use:focusPanel>
            {draft.id ? draft.name : tr("operations.newGroup")}
          </h2>
          <ActionIcon action="close" label={tr("operations.closeDetails")} onclick={closePanel} />
        </header>
        <div class="detail-content">
          {@render notices()}
          <GroupDetails
            {selection}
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
        aria-label={tr("operations.instanceDetails")}
        inert={!!editing}
        class:behind-editor={!!editing}
        transition:panelTransition
        onintroend={() => {
          if (panel === "instance") instanceListReady = true;
        }}
      >
        {#if selection.operation}
          <SelectionBar {selection} busy={busy || filesLoading || !!filesError} />
        {/if}
        <header class="detail-heading">
          <h2 tabindex="-1" use:focusPanel>
            {form.id ? form.name : tr("operations.addGameInstance")}
          </h2>
          {#if form.id}
            <ActionIcon action="refresh" label={tr("operations.refreshMods")} disabled={busy || filesLoading}
              onclick={() => loadInstance(instanceId, true)} />
          {/if}
          <ActionIcon action="close" label={tr("operations.closeDetails")} onclick={closePanel} />
        </header>
        <div class="detail-content">
          {@render notices()}
          <InstanceDetails
            bind:form
            bind:importMods
            {selection}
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
              createGroup: paths => {
                pendingPaths = paths;
                groupName = currentInstance?.name || tr("operations.instanceGroup");
                groupEnvironment = clone(currentInstance!.environment);
                openDialog("instanceGroup");
              },
              copy: paths => {
                pendingPaths = paths;
                targetInstance =
                  data.instances.find((i) => i.id !== instanceId)?.id || "";
                openDialog("copyInstance");
              },
              enrich: paths =>
                startOnline({
                  kind: "enrich",
                  instanceId,
                  files: paths,
                  refresh: true,
                }),
              editConfig: openConfig,
            }}
          />
        </div>
      </section>
    {/if}
    {#if editing}
      <section class="detail-view config-workspace" aria-label={tr("operations.modConfigurationEditor")} transition:panelTransition>
        {#key editing}
          <ConfigEditor bind:this={editor} instance={editing.instance} file={editing.file} initialMod={editing.modId} onclose={closeConfig}/>
        {/key}
      </section>
    {/if}
  </main>
  {#if keepPackTask && section !== "modpacks"}
    {@const importing = packSession.plan?.importing}
    {@const view = packSession.view}
    {@const totalBytes = view?.download ? view.download.totalBytes : view?.totalBytes}
    {@const checkingFiles = !importing && packSession.running && !view?.question && !!view?.totalFiles}
    <button
      class="background-pack motion-appear"
      type="button"
      aria-label={tr(importing ? "operations.returnToImport" : "operations.returnToExport")}
      disabled={busy || migrationBlocked}
      onclick={() => navigate("modpacks")}
    >
      <strong>{packSession.taskName || packSession.plan?.metadata.name}</strong>
      <span class="background-pack-phase">
        {view?.question ? tr("operations.waitingForInput") : uiText(view?.phase ?? "", view?.ui) || (packSession.error ? tr("progress.operationFailed") : tr(importing ? "operations.preparingImport" : "progress.preparingExport"))}
        {#if view?.totalFiles && (importing || checkingFiles)}<span>{tr("operations.files", { done: view.completedFiles, total: view.totalFiles })}</span>{/if}
      </span>
      {#if !importing && view?.currentFile}
        <span class="background-pack-file" title={view.currentFile}>{view.currentFile}</span>
      {/if}
      {#if checkingFiles && view}
        <progress aria-label={tr("common.currentStep")} max={view.totalFiles} value={view.completedFiles}></progress>
      {:else if totalBytes}
        <progress aria-label={view?.download ? tr("common.totalDownloadProgress") : tr("common.currentStep")} max={totalBytes} value={view?.download?.doneBytes ?? view?.doneBytes ?? 0}></progress>
      {:else if packSession.running && !view?.question && view?.state !== "cancelling"}
        <progress aria-label={tr(importing ? "operations.importInProgress" : "progress.exportingModpack")}></progress>
      {/if}
    </button>
  {/if}
</div>

{#snippet notices()}
  {#if error}
    <div class="banner error motion-appear" role="alert">
      {error}
      <button onclick={() => (error = "")} aria-label={tr("operations.dismissError")}>×</button>
    </div>
  {/if}
  {#if residuals.length}
    <div class="banner warning">
      {tr("operations.filesFromAPreviousOperationRemain")}
    </div>
  {/if}
{/snippet}

{#snippet pagination()}
  {#if pageCount > 1}
    <footer class="pagination">
      <button
        disabled={libraryBrowser.page === 0}
        onclick={() => libraryBrowser.page--}>{tr("common.previous")}</button
      >
      <span>{libraryBrowser.page + 1} / {pageCount}</span>
      <button
        disabled={libraryBrowser.page + 1 >= pageCount}
        onclick={() => libraryBrowser.page++}>{tr("common.next")}</button
      >
    </footer>
  {/if}
{/snippet}

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={operations.open}
  title={deletingGroup
    ? tr("operations.deleteGroup")
    : importingPreview
      ? tr("operations.importConflicts")
      : appendFlow
        ? tr("operations.reviewAdditions")
        : tr("operations.operationPreview")}
  {busy}
>
  {#if preview && deletingGroup}
    <p>{tr("operations.deletingPermanentlyRemovesThisGroupAnd", { name: deletingGroup.name })}</p>
    <p>{tr("operations.libraryFilesAndInstancesUsingThis")}</p>
    <div class="dialog-actions">
      <!-- svelte-ignore a11y_autofocus (删除确认默认聚焦取消。) -->
      <button
        class="primary"
        autofocus
        disabled={busy}
        onclick={() => (operations.open = false)}>{tr("common.cancel")}</button
      >
      <button class="danger" disabled={busy} onclick={execute}>{tr("common.deleteGroup")}</button>
    </div>
  {:else if preview}
    {#if importingPreview}<p>
        {tr("operations.someFilesCannotBeImportedReview")}
      </p>{:else}
      <p>{tr("operations.reviewAllChangesBelowSuccessfulChanges")}</p>
      <ul class="change-list">
        {#each preview.changes as change}
          <li>{uiText(change, preview.messages?.[change])}</li>
        {/each}
      </ul>
    {/if}
    {#if preview.excluded?.length}
      <section class="excluded-instances" aria-label={tr("operations.excludedInstances")}>
        <strong>{tr("operations.instancesNotAdded")}</strong>
        <ul>
          {#each preview.excluded as item}<li>{uiText(item, preview.messages?.[item])}</li>{/each}
        </ul>
      </section>
    {/if}
    {#each importingPreview ? preview.skippedItems.map((item) => item.message) : preview.notices as notice}
      <p class="notice">{uiText(notice, preview.messages?.[notice])}</p>
    {/each}{#if preview.blockers.length}
      <div class="banner error">
        <strong>{tr("operations.resolveTheseIssuesBeforeContinuing")}</strong>
        <ul>
          {#each preview.blockers as blocker}
            <li>{uiText(blocker, preview.messages?.[blocker])}</li>
          {/each}
        </ul>
      </div>
    {/if}{#if preview.compatibility.length}
      <div class="banner warning">
        <strong>{tr("operations.declaredCompatibilityIssues")}</strong>
        <ul>
          {#each preview.compatibility as item}
            <li>{uiText(item, preview.messages?.[item])}</li>
          {/each}
        </ul>
        {#if !appendFlow}<label class="check"
            ><input
              type="checkbox"
              bind:checked={operations.force}
            />{tr("operations.iUnderstandTheCompatibilityIssuesAnd")}</label
          >{/if}
      </div>
    {/if}
    <p class="muted">{tr("operations.declaredCompatibilityDoesNotRuleOut")}</p>
    <div class="dialog-actions">
      <button disabled={busy} onclick={() => (operations.open = false)}
        >{tr("common.cancel")}</button
      >
      <button
        class="primary"
        disabled={busy ||
          blocked ||
          (preview.compatibility.length > 0 && !force && !appendFlow)}
        onclick={() => {
          if (appendFlow) force = true;
          void execute();
        }}>{busy ? tr("operations.applying") : appendFlow ? tr("operations.continueAdding") : tr("operations.applyChanges")}</button
      >
    </div>
  {/if}
</Modal>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={dialogOpen}
  title={dialog === "applyGroup"
    ? tr("common.applyGroup")
    : dialog === "appendGroup"
      ? tr("operations.chooseAGroupToAdd")
      : dialog === "copyInstance"
        ? tr("common.copyToInstance")
        : dialog === "instance"
          ? tr("operations.instanceDetailsLabel")
          : dialog === "repair"
            ? tr("operations.repairLibraryReferences")
            : dialog === "addGroup"
              ? tr("operations.addToGroup")
              : dialog === "copyGroup"
                ? tr("common.copyGroup")
                : dialog === "instanceGroup"
                  ? tr("operations.createGroupFromInstance")
                  : dialog === "replace"
                    ? tr("common.replaceFile")
                    : tr("common.importMods")}
  {busy}
>
  {#if dialog === "repair"}
    <Dropdown
      label={tr("operations.replacementFile")}
      bind:value={repairNew}
      searchable
      placeholder={tr("operations.chooseAValidFile")}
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
      />{tr("operations.repairAllGroupsReferencingThisFile")}</label
    >
    <p>{tr("operations.keepTheEnabledStateEachGroup")}</p>
    <button
      disabled={busy || !repairNew}
      onclick={() =>
        propose({
          kind: "repair",
          oldId: repairOld,
          newId: repairNew,
          groupId: repairAll ? null : groupId,
        })}>{tr("operations.previewRepair")}</button
    >
  {:else if dialog === "applyGroup"}
    <Dropdown
      label={tr("common.targetInstance")}
      bind:value={groupTarget}
      options={instanceOptions}
      searchable
      placeholder={tr("common.chooseAnInstance")}
      searchPlaceholder={tr("common.searchByNameOrFolder")}
    />
    <fieldset class="operation-options">
      <legend>{tr("operations.mode")}</legend>
      <label class="operation-option"
        ><input type="radio" name="group-apply-mode" bind:group={groupApplyMode} value="append" />
        <span
          ><strong>{tr("operations.add")}</strong><small
            >{tr("operations.addThisGroupToTheTarget")}</small
          ></span
        >
      </label>
      <label class="operation-option"
        ><input type="radio" name="group-apply-mode" bind:group={groupApplyMode} value="switch" />
        <span
          ><strong>{tr("operations.switch")}</strong><small
            >{tr("operations.matchTheManagedModsAndTheir")}</small
          ></span
        >
      </label>
    </fieldset>
    <small>{tr("operations.thisUsesTheSavedVersionOf")}</small>
    <div class="dialog-actions">
      <button disabled={busy} onclick={() => (dialogOpen = false)}>{tr("common.cancel")}</button>
      <button
        class="primary"
        disabled={busy || !groupTarget}
        onclick={applyGroup}>{tr("operations.next")}</button
      >
    </div>
  {:else if dialog === "appendGroup"}
    <p>
      {tr("operations.chooseAGroupToAddTo", { name: currentInstance?.name })}
    </p>
    <Dropdown
      label={tr("navigation.groups")}
      bind:value={appendGroupId}
      searchable
      placeholder={tr("operations.chooseAModGroup")}
      options={data.groups.map((g) => ({
        value: g.id,
        label: g.name,
        description: tr("operations.mcMods", { loader: loaderNames[g.loader], version: g.minecraftVersion || tr("common.notSpecified"), count: g.entries.length }),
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
        })}>{tr("operations.next")}</button
    >
  {:else if dialog === "copyInstance"}
    <p>
      {tr("operations.copyModsToTheTargetInstance", { count: pendingPaths.length })}
    </p>
    <Dropdown
      label={tr("common.targetInstance")}
      bind:value={targetInstance}
      searchable
      placeholder={tr("common.chooseAnInstance")}
      searchPlaceholder={tr("common.searchByNameOrFolder")}
      options={instanceOptions.filter((option) => option.value !== instanceId)}
    />
    <button
      disabled={busy || !targetInstance}
      onclick={() =>
        startOnline({
          kind: "copy",
          sourceId: instanceId,
          targetId: targetInstance,
          paths: pendingPaths,
        })}>{tr("operations.next")}</button
    >
  {:else if dialog === "copyGroup" || dialog === "instanceGroup"}
    <label>{tr("operations.newGroupName")}<input bind:value={groupName} /> </label>
    <div class="form-grid">
      <Dropdown
        label={tr("common.loader")}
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
        dialog === "copyGroup" ? createCopiedGroup() : instanceAction("group", pendingPaths)}
      >{tr("operations.createGroup")}</button
    >
  {:else}
    <p>
      {dialog === "replace"
        ? tr("operations.replacingAFileChangesAllGroups")
        : tr("operations.filesAreCopiedToTheLibrary")}
    </p>
    <label
      >{tr("operations.filePathsOnePerLine")}<textarea rows="6" bind:value={inputPaths}
      ></textarea>
    </label>
    <div class="dialog-actions">
      <button disabled={busy} onclick={pickFiles}>{tr("operations.chooseFiles")}</button>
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
        >{dialog === "replace" ? tr("operations.previewChanges") : tr("common.import")}</button
      >
    </div>
  {/if}
</Modal>

<Modal
  bind:open={instanceDeletionOpen}
  title={tr("common.deleteInstance")}
  {busy}
  windowTitlebar={modalWindowTitlebar}
>
  {#if deletingInstance}
    <p>
      {tr("operations.deletingPermanentlyRemovesTheFoldersAnd", { name: deletingInstance.name })}
    </p>
    <p class="mono">{deletingInstance.directory}</p>
    <p>{tr("operations.stopManagingToKeepTheGame")}</p>
    {#if instanceDeletionError}<p class="banner error" role="alert">
        {uiText(instanceDeletionError)}
      </p>{/if}
    <div class="dialog-actions">
      <!-- svelte-ignore a11y_autofocus (删除确认默认聚焦安全选项。) -->
      <button
        class="primary"
        autofocus
        disabled={busy}
        onclick={() => (instanceDeletionOpen = false)}>{tr("common.cancel")}</button
      >
      <button disabled={busy} onclick={() => removeInstance(false)}
        >{tr("operations.stopManaging")}</button
      >
      <button
        class="danger"
        disabled={busy}
        onclick={() => removeInstance(true)}>{tr("operations.deletePermanently")}</button
      >
    </div>
  {/if}
</Modal>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={memberPicker}
  title={pickerMode === "group"
    ? tr("operations.editModsInLabel", { name: draft.name })
    : tr("common.addFromLibrary")}
  {busy}
>
  <p>
    {pickerMode === "group"
      ? tr("operations.selectTheVersionsToIncludeUpdate")
      : tr("operations.chooseTheFilesToAddTo")}
  </p>
  <label
    >{tr("operations.searchLibrary")}<input
      bind:value={memberSearch}
      oninput={() => (memberPage = 0)}
      placeholder={tr("operations.nameModIDOrFileName")}
    /></label
  >
  {#if memberError}<p class="banner error" role="alert">{memberError}</p>{/if}
  <div class="member-files">
    {#each memberFiles as f}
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
        {tr("operations.noMatchingLibraryFiles")}
      </p>{/if}
  </div>
  <div class="pagination">
    <span>{tr("selection.selectedCount", { count: memberIds.length })}</span>
    <SelectionMenu page={memberFiles.map(f => f.id)} ids={memberIds}
      onchange={ids => { memberIds = ids; memberError = ""; }} />
    <span class="spacer"></span>
    <button disabled={!memberPage} onclick={() => memberPage--}>{tr("common.previous")}</button
    ><span
      >{memberPage + 1} / {Math.max(
        1,
        Math.ceil(memberMatches.length / 50),
      )}</span
    ><button
      disabled={(memberPage + 1) * 50 >= memberMatches.length}
      onclick={() => memberPage++}>{tr("common.next")}</button
    >
  </div>
  {#if pickerMode === "group"}
    <label class="check"
      ><input
        type="checkbox"
        bind:checked={replaceGroupConflicts}
      />{tr("operations.replaceOldVersionsWithNewSelections")}</label
    >
  {/if}
  <div class="dialog-actions">
    <button onclick={() => (memberPicker = false)}>{tr("common.cancel")}</button><button
      class="primary"
      onclick={confirmMembers}
      >{pickerMode === "group" ? tr("operations.updateSelection") : tr("operations.next")}</button
    >
  </div>
</Modal>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={statePicker}
  title={tr("operations.manageModsIn", { name: currentInstance?.name || "" })}
  {busy}
>
  <p>
    {tr("operations.checkToEnableOrUncheckTo")}
  </p>
  <label
    >{tr("common.searchMods")}<input
      bind:value={stateSearch}
      oninput={() => (statePage = 0)}
      placeholder={tr("operations.nameModIDOrFileName")}
    /></label
  >
  <div class="selection-bar">
    <button disabled={busy} onclick={() => setFilteredStates(true)}>{tr("operations.enableFiltered")}</button><button
      disabled={busy}
      onclick={() => setFilteredStates(false)}>{tr("operations.disableFiltered")}</button
    ><span>{tr("operations.changes", { count: stateChanges.length })}</span>
  </div>
  <div class="member-files instance-state-files">
    {#each stateMatches.slice(statePage * 50, statePage * 50 + 50) as f}<label
        class="file-row check"
        ><input
          type="checkbox"
          aria-label={tr("operations.enable", { name: label(f) })}
          checked={desiredStates[f.path]}
          disabled={busy}
          onchange={(e) => {
            resetStateSaveIssue();
            desiredStates[f.path] = e.currentTarget.checked;
          }}
        /><ModFileInfo file={f} tags={data.tags} /><ModVersions file={f} /><span
          class="badge">{desiredStates[f.path] ? tr("common.enabled") : tr("common.disabled")}</span
        ></label
      >{/each}{#if !stateMatches.length}<p class="empty">
        {tr("operations.noMatchingInstanceMods")}
      </p>{/if}
  </div>
  <div class="pagination">
    <button disabled={!statePage} onclick={() => statePage--}>{tr("common.previous")}</button
    ><span
      >{statePage + 1} / {Math.max(
        1,
        Math.ceil(stateMatches.length / 50),
      )}</span
    ><button
      disabled={(statePage + 1) * 50 >= stateMatches.length}
      onclick={() => statePage++}>{tr("common.next")}</button
    >
  </div>
  {#if stateSaveIssue}
    <div
      class="banner"
      class:warning={stateSaveIssue.canOverride}
      class:error={!stateSaveIssue.canOverride}
      role="alert"
    >
      {stateSaveIssue.messages.map(line => uiText(line)).join("\n")}
    </div>
    {#if stateSaveIssue.canOverride}
      <label class="check">
        <input type="checkbox" disabled={busy} bind:checked={acceptStateWarnings} />
        {tr("operations.ignoreTheseCompatibilityWarnings")}
      </label>
    {/if}
  {/if}
  <div class="dialog-actions">
    <button disabled={busy} onclick={() => (statePicker = false)}>{tr("common.cancel")}</button><button
      class="primary"
      disabled={busy ||
        !stateChanges.length ||
        (stateSaveIssue?.canOverride && !acceptStateWarnings)}
      onclick={saveInstanceStates}>{tr("common.save")}</button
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
          >MC {i.environment.minecraftVersion || tr("common.unknown")} · {counts[i.id] ===
          undefined
            ? tr("operations.counting")
            : counts[i.id] === null
              ? tr("operations.countUnavailable")
              : tr("operations.mods", { count: counts[i.id] })}</span
        ></span
      >
      <span class="entity-description mono" use:tooltip={i.directory}
        >{i.directory}</span
      >
    </button>
    <div class="entity-actions">
      <ActionIcon
        action="folder"
        label={tr("operations.openGameFolderFor", { name: i.name })}
        disabled={busy}
        onclick={() => perform(() => manager.open(i.id, false))}
      />
      <ActionIcon
        action="delete"
        label={tr("operations.deleteInstance", { name: i.name })}
        disabled={busy}
        onclick={() => openInstanceDeletion(i)}
      />
    </div>
  </div>
{/snippet}

<Modal
  bind:open={rootManagerOpen}
  title={tr("operations.manageGameFolders")}
  {busy}
  windowTitlebar={modalWindowTitlebar}
>
  <p>
    {tr("operations.addAMinecraftRootFolderE")}
  </p>
  <section class="root-management-list" aria-label={tr("operations.registeredFolders")}>
    {#each gameRoots as root}
      <article class="root-management-row">
        <div class="grow">
          <strong class="mono">{root.directory}</strong><small
            >{tr("operations.instances", { count: root.instanceIds.length, mode: root.isolated
              ? tr("operations.isolated")
              : tr("operations.sharedRootMods") })}</small
          >
        </div>
        <button
          disabled={busy}
          onclick={() => manageRoot({ kind: "scanGameRoot", id: root.id })}
          >{tr("operations.rescan")}</button
        >
        <button
          class="danger"
          disabled={busy}
          onclick={() => manageRoot({ kind: "removeGameRoot", id: root.id })}
          >{tr("operations.removeFolder")}</button
        >
      </article>
    {/each}
    {#if !gameRoots.length}<p class="empty">{tr("operations.noGameFoldersAdded")}</p>{/if}
  </section>
  <label
    >{tr("operations.gameRootFolder")}<input
      bind:value={rootPath}
      placeholder={tr("operations.chooseTheGameRootMinecraft")}
    /></label
  >
  <div>
    <button disabled={busy} onclick={pickGameRoot}>{tr("common.chooseGameFolder")}</button>
  </div>
  <Dropdown
    label={tr("operations.modFolderForNewInstances")}
    bind:value={rootIsolated}
    options={[
      { value: true, label: tr("operations.isolatedVersionsVersionNameMods") },
      { value: false, label: tr("operations.sharedRootMods") },
    ]}
  />
  <small
    >{tr("operations.existingInstancesAreGroupedAutomaticallyAnd")}</small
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
        })}>{tr("operations.scanAndPreview")}</button
    >
  </div>
</Modal>

<OnlinePanel
  bind:open={onlineOpen}
  showWindowTitle={section !== "instances"}
  request={onlineRequest}
  onchanged={onlineChanged}
/>

<Modal
  windowTitlebar={modalWindowTitlebar}
  bind:open={failureOpen}
  title={tr("common.operationFailed")}
  ><p class="banner error" role="alert">{failureMessage}</p>
  <button onclick={() => (failureOpen = false)}>{tr("common.ok")}</button></Modal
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
