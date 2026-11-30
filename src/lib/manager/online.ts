import { invoke } from "@tauri-apps/api/core";
import { get, writable } from "svelte/store";
import type {
  FileOnlineInfo,
  DownloadSource,
  DownloadSources,
  PlatformSettingsStatus,
  OnlineTask,
  OnlineProgress,
  OnlineRequest,
  OnlineAction,
} from "../generated/Online";

export const online = {
  settings: () => invoke<PlatformSettingsStatus>("platform_settings"),
  saveKey: (key: string | null) =>
    invoke<PlatformSettingsStatus>("platform_key_save", { key }),
  validateKey: () => invoke<PlatformSettingsStatus>("platform_key_validate"),
  progress: (id: string) => invoke<OnlineProgress>("online_progress", { id }),
  session: (id: string) => invoke<OnlineTask>("online_session", { id }),
  start: (request: OnlineRequest) =>
    invoke<OnlineTask>("online_start", { request }),
  action: (task: OnlineTask, action: OnlineAction) =>
    invoke<OnlineTask>("online_action", {
      id: task.id,
      revision: task.revision,
      action,
    }),
  dismiss: (id: string) => invoke<void>("online_dismiss", { id }),
};
export const downloadSources = writable<DownloadSources | null>(null);
export const pendingDownloadSources = writable(
  new Set<DownloadSource>(),
);
export const pendingDownloadOrder = writable(false);
let sourceWrite = 0,
  pendingWrites = 0;
let sourceWrites: Promise<unknown> = Promise.resolve();
export async function loadDownloadSources() {
  const revision = sourceWrite;
  const settings = await invoke<DownloadSources>("download_sources");
  if (revision === sourceWrite && !pendingWrites) downloadSources.set(settings);
}
function queueSourceWrite(settings: () => DownloadSources | null) {
  sourceWrite++;
  pendingWrites++;
  const save = sourceWrites
    .then(async () => {
      downloadSources.set(
        await invoke<DownloadSources>("download_sources_save", {
          settings: settings(),
        }),
      );
      return true;
    })
    .finally(() => {
      pendingWrites--;
    });
  sourceWrites = save.catch(() => {});
  return save;
}
export async function setDownloadSource(
  key: DownloadSource,
  enabled: boolean,
) {
  if (!get(downloadSources) || get(pendingDownloadSources).has(key)) return;
  pendingDownloadSources.update((keys) => new Set([...keys, key]));
  try {
    await queueSourceWrite(() => ({
      ...get(downloadSources)!,
      [key]: enabled,
    }));
  } finally {
    pendingDownloadSources.update(
      (keys) => new Set([...keys].filter((other) => other !== key)),
    );
  }
}
export async function moveDownloadSource(key: DownloadSource, offset: -1 | 1) {
  if (!get(downloadSources) || get(pendingDownloadOrder)) return;
  pendingDownloadOrder.set(true);
  try {
    await queueSourceWrite(() => {
      const current = get(downloadSources)!;
      const priority: DownloadSources["priority"] = [...current.priority];
      const from = priority.indexOf(key);
      const to = from + offset;
      if (from >= 0 && to >= 0 && to < priority.length) {
        [priority[from], priority[to]] = [priority[to]!, priority[from]!];
      }
      return { ...current, priority };
    });
  } finally {
    pendingDownloadOrder.set(false);
  }
}
export const resetDownloadSources = () => queueSourceWrite(() => null);
export const onlineRevision = writable(0);
export const fileInformation = writable<Record<string, FileOnlineInfo | null>>(
  {},
);
const pending = new Map<string, string>();
const inFlight = new Map<string, string>();
const versions = new Map<string, number>();
let generation = 0;
let active = 0;
let scheduled = false;
const tokenFor = (hash: string) => `${generation}:${versions.get(hash) || 0}`;
export function refreshOnlineInformation(hashes?: string[]) {
  if (hashes) {
    for (const hash of hashes) {
      versions.set(hash, (versions.get(hash) || 0) + 1);
      pending.delete(hash);
    }
    fileInformation.update((all) => {
      const next = { ...all };
      for (const hash of hashes) delete next[hash];
      return next;
    });
  } else {
    generation++;
    versions.clear();
    pending.clear();
    fileInformation.set({});
  }
  onlineRevision.update((v) => v + 1);
}
export function loadOnlineInformation(hash: string) {
  if (!hash || hash in get(fileInformation)) return;
  const token = tokenFor(hash);
  if (inFlight.get(hash) === token || pending.get(hash) === token) return;
  pending.set(hash, token);
  schedule();
}
function schedule() {
  if (scheduled) return;
  scheduled = true;
  queueMicrotask(() => {
    scheduled = false;
    while (active < 2 && pending.size) {
      const batch = [...pending].slice(0, 500);
      for (const [hash, token] of batch) {
        pending.delete(hash);
        inFlight.set(hash, token);
      }
      active++;
      void invoke<Record<string, FileOnlineInfo>>("online_information", {
        hashes: batch.map(([hash]) => hash),
      })
        .then((result) => {
          const current = batch.filter(
            ([hash, token]) => tokenFor(hash) === token,
          );
          if (!current.length) return;
          fileInformation.update((all) => ({
            ...all,
            ...Object.fromEntries(current.map(([h]) => [h, result[h] || null])),
          }));
        })
        .catch(() => {
          /* 失败释放占位，后续显式读取可重试，不自动循环。 */
        })
        .finally(() => {
          active--;
          for (const [hash, token] of batch)
            if (inFlight.get(hash) === token) inFlight.delete(hash);
          if (pending.size) schedule();
        });
    }
  });
}
