import type { ChangeScope } from "../generated/Commands";

import { formatError } from "./errors";
import { onMount, onDestroy, untrack } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { migrationSession } from "./migrationSession";
import { notify } from "../components/toasts";
import type { LibraryCatalog, ManagedInstance } from "../generated/Library";
import type {
  MigrationDiscovery,
  MigrationEstimate,
  MigrationRoot,
  MigrationMode,
  MigrationPreview,
  MigrationProgress,
  MigrationOutcome,
} from "../generated/Migration";

export function createMigrationController(
  source: ManagedInstance,
  getCatalog: () => LibraryCatalog,
  onclose: () => void,
  onchanged: (scope?: ChangeScope) => Promise<void>,
) {
  let blocked = $state(false);
  const rootFor = (id: string) =>
    getCatalog().gameRoots.find((r) => r.instanceIds.includes(id));
  const defaultRoot = (id: string): MigrationRoot =>
    rootFor(id)?.isolated === false ? "gameRoot" : "instance";
  let open = $state(true),
    sourceRoot = $state<MigrationRoot>(untrack(() => defaultRoot(source.id)));
  let targetId = $state(
    untrack(
      () => getCatalog().instances.find((i) => i.id !== source.id)?.id || "",
    ),
  );
  let targetRoot = $state<MigrationRoot>(untrack(() => defaultRoot(targetId)));
  let mode = $state<MigrationMode>("copy"),
    selected = $state<string[]>([]);
  let discovery = $state<MigrationDiscovery | null>(null),
    preview = $state<MigrationPreview | null>(null);
  let estimate = $state<MigrationEstimate>({
    bytes: "0",
    files: 0,
    skipped: [],
  });
  let pendingEstimate: Promise<void> | null = null;
  let working = $state(false),
    running = $state(false),
    confirming = $state(false),
    cancelling = $state(false);
  let error = $state(""),
    outcome = $state<MigrationOutcome | null>(null),
    progress = $state<MigrationProgress | null>(null);
  let query = $state<Record<string, string>>({});
  let disposed = false,
    debounce: ReturnType<typeof setTimeout>,
    poll: ReturnType<typeof setTimeout>;
  let generation = 0;
  let pollGeneration = 0;
  const selectedIds = $derived(new Set(selected));
  const nameCounts = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const instance of getCatalog().instances)
      counts.set(instance.name, (counts.get(instance.name) || 0) + 1);
    return counts;
  });
  const categories = [
    { id: "settings", name: "原版游戏设置" },
    { id: "servers", name: "服务器列表" },
    { id: "resources", name: "材质包" },
    { id: "shaders", name: "光影包" },
    { id: "saves", name: "存档" },
    { id: "dh", name: "Distant Horizons" },
    { id: "xaero", name: "Xaero 地图与路标" },
  ];
  const target = $derived(
    getCatalog().instances.find((i) => i.id === targetId),
  );
  const targetPath = $derived(
    targetRoot === "gameRoot"
      ? rootFor(targetId)?.directory
      : target?.directory,
  );
  const percent = $derived(
    progress && Number(progress.totalBytes) > 0
      ? Math.min(
          100,
          (Number(progress.bytes) / Number(progress.totalBytes)) * 100,
        )
      : 0,
  );
  const size = (value: string) => {
    const n = Number(value);
    return n >= 1073741824
      ? `${(n / 1073741824).toFixed(2)} GB`
      : n >= 1048576
        ? `${(n / 1048576).toFixed(1)} MB`
        : n >= 1024
          ? `${(n / 1024).toFixed(1)} KB`
          : `${n} B`;
  };
  $effect(() => {
    blocked = working || running;
  });
  $effect(() => {
    if (!open && !working && !running) onclose();
  });
  function stopPolling() {
    pollGeneration++;
    clearTimeout(poll);
  }
  function startPolling() {
    stopPolling();
    void polling(pollGeneration);
  }
  async function polling(token: number) {
    try {
      const next = await invoke<MigrationProgress>("migration_progress");
      if (token !== pollGeneration || disposed) return;
      progress = next;
    } catch {
      /* 下次进度查询重试。 */
    }
    if (token === pollGeneration && !disposed && (working || running))
      poll = setTimeout(() => void polling(token), 150);
  }
  async function discover() {
    clearTimeout(debounce);
    generation++;
    selected = [];
    preview = null;
    estimate = { bytes: "0", files: 0, skipped: [] };
    confirming = false;
    outcome = null;
    error = "";
    progress = null;
    working = true;
    try {
      await pendingEstimate;
      if (disposed) return;
      if (discovery)
        await migrationSession("migration_release", { id: discovery.id });
      discovery = await migrationSession<MigrationDiscovery>(
        "migration_discover",
        {
          sourceId: source.id,
          root: sourceRoot,
        },
      );
    } catch (e) {
      discovery = null;
      error = formatError(e);
    } finally {
      working = false;
      stopPolling();
    }
  }
  function changed() {
    generation++;
    clearTimeout(debounce);
    preview = null;
    outcome = null;
    error = "";
    confirming = false;
    if (!selected.length) estimate = { bytes: "0", files: 0, skipped: [] };
    else if (discovery && targetId) debounce = setTimeout(updateEstimate, 300);
  }
  function setSelection(next: string[]) {
    if (
      next.length === selected.length &&
      next.every((id) => selectedIds.has(id))
    )
      return;
    selected = next;
    changed();
  }
  function choose(id: string, checked: boolean) {
    setSelection(
      checked
        ? [...new Set([...selected, id])]
        : selected.filter((v) => v !== id),
    );
  }
  function request() {
    return {
      discoveryId: discovery!.id,
      targetId,
      targetRoot,
      mode,
      itemIds: [...selected],
    };
  }
  function updateEstimate() {
    if (
      pendingEstimate ||
      disposed ||
      working ||
      running ||
      !discovery ||
      !selected.length ||
      !targetId
    )
      return;
    const token = generation;
    // 同时最多一个统计请求；快速连选只补查最新选择，旧结果和错误不覆盖当前界面。
    pendingEstimate = migrationSession<MigrationEstimate>(
      "migration_estimate",
      { request: request() },
    )
      .then((result) => {
        if (token === generation && !disposed) estimate = result;
      })
      .catch((e) => {
        if (token === generation && !disposed) error = formatError(e);
      })
      .finally(() => {
        pendingEstimate = null;
        if (token !== generation && !disposed && !working && !running) {
          clearTimeout(debounce);
          debounce = setTimeout(updateEstimate, 300);
        }
      });
  }
  async function prepare() {
    clearTimeout(debounce);
    if (!discovery || !selected.length || !targetId) return;
    generation++;
    working = true;
    error = "";
    cancelling = false;
    progress = null;
    startPolling();
    try {
      await pendingEstimate;
      if (cancelling) {
        error = "已取消，未修改文件";
        return;
      }
      const result = await migrationSession<MigrationPreview>(
        "migration_prepare",
        {
          request: request(),
        },
      );
      if (disposed) return;
      if (cancelling) {
        error = "已取消，未修改文件";
        return;
      }
      preview = result;
      estimate = result;
      if (result.conflicts.length) confirming = true;
      else await execute(false);
    } catch (e) {
      error = formatError(e);
      preview = null;
    } finally {
      working = false;
      stopPolling();
    }
  }
  async function execute(replace: boolean) {
    if (!preview) return;
    running = true;
    confirming = false;
    cancelling = false;
    error = "";
    startPolling();
    try {
      outcome = await invoke<MigrationOutcome>("migration_execute", {
        id: preview.id,
        replace,
      });
      if (outcome.success) {
        try {
          await onchanged(outcome.scope);
        } catch (e) {
          error = `迁移已完成，但记录刷新失败：${formatError(e)}。请关闭窗口后刷新实例。`;
        }
        notify(
          outcome.message,
          outcome.skipped.length || outcome.residuals.length
            ? "warning"
            : "success",
        );
        if (!error && !outcome.skipped.length && !outcome.residuals.length) {
          working = false;
          running = false;
          open = false;
        }
      } else error = outcome.message;
      preview = null;
    } catch (e) {
      error = formatError(e);
      preview = null;
    } finally {
      running = false;
      stopPolling();
    }
  }
  async function cancel() {
    cancelling = true;
    try {
      await invoke("migration_cancel");
    } catch (e) {
      error = formatError(e);
      cancelling = false;
    }
  }
  onMount(() => {
    void discover();
    let unlisten: (() => void) | undefined;
    void listen("migration-close-blocked", () =>
      notify("迁移正在处理，请先取消迁移并等待回退完成", "info"),
    ).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => unlisten?.();
  });
  onDestroy(() => {
    disposed = true;
    generation++;
    clearTimeout(debounce);
    stopPolling();
    const id = discovery?.id;
    if (pendingEstimate) void invoke("migration_cancel").catch(() => {});
    if (id) void migrationSession("migration_release", { id }).catch(() => {});
    blocked = false;
  });

  return {
    get open() {
      return open;
    },
    set open(value: typeof open) {
      open = value;
    },
    get sourceRoot() {
      return sourceRoot;
    },
    set sourceRoot(value: typeof sourceRoot) {
      sourceRoot = value;
    },
    get targetId() {
      return targetId;
    },
    set targetId(value: typeof targetId) {
      targetId = value;
    },
    get targetRoot() {
      return targetRoot;
    },
    set targetRoot(value: typeof targetRoot) {
      targetRoot = value;
    },
    get mode() {
      return mode;
    },
    set mode(value: typeof mode) {
      mode = value;
    },
    get selected() {
      return selected;
    },
    set selected(value: typeof selected) {
      selected = value;
    },
    get discovery() {
      return discovery;
    },
    get preview() {
      return preview;
    },
    get estimate() {
      return estimate;
    },
    get working() {
      return working;
    },
    get running() {
      return running;
    },
    get confirming() {
      return confirming;
    },
    set confirming(value: typeof confirming) {
      confirming = value;
    },
    get cancelling() {
      return cancelling;
    },
    get error() {
      return error;
    },
    get outcome() {
      return outcome;
    },
    set outcome(value: typeof outcome) {
      outcome = value;
    },
    get progress() {
      return progress;
    },
    get query() {
      return query;
    },
    get categories() {
      return categories;
    },
    get selectedIds() {
      return selectedIds;
    },
    get nameCounts() {
      return nameCounts;
    },
    get targetPath() {
      return targetPath;
    },
    get percent() {
      return percent;
    },
    get blocked() {
      return blocked;
    },
    discover,
    changed,
    choose,
    setSelection,
    prepare,
    execute,
    cancel,
    size,
    rootFor,
    defaultRoot,
  };
}
