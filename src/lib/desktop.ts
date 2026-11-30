import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import type { BootstrapInfo } from "./generated/BootstrapInfo";
import type { ConfigInspection } from "./generated/Config";
import type {
  FileOperationRecord,
  ModOperationPreview,
  ModOperationRequest,
} from "./generated/ModOperations";
import type {
  InstanceRecord,
  InstanceEnvironment,
  ScanTask,
  ScanReport,
  ModPage,
  ModArtifact,
  ConfigPage,
  ModListFilter,
} from "./generated/Instances";

function command<T>(name: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri()) return Promise.reject(new Error("DESKTOP_REQUIRED"));
  return invoke<T>(name, args);
}

export const desktop = {
  writePolicy: (id: string, readOnly: boolean) =>
    command<InstanceRecord>("instance_write_policy", { id, readOnly }),
  scanState: (id: string) =>
    command<ScanTask | null>("instance_scan_state", { id }),
  pickJar: () => command<string | null>("mod_pick_file"),
  previewMod: (request: ModOperationRequest) =>
    command<ModOperationPreview>("mod_operation_preview", { request }),
  executeMod: (id: string, acknowledged: string[], confirmedStopped: boolean) =>
    command<FileOperationRecord>("mod_operation_execute", {
      id,
      acknowledged,
      confirmedStopped,
    }),
  cancelMod: (id: string) => command<boolean>("mod_operation_cancel", { id }),
  modHistory: () => command<FileOperationRecord[]>("mod_operation_history"),
  abandonMod: (id: string) => command<void>("mod_operation_abandon", { id }),
  instances: () => command<InstanceRecord[]>("instance_list"),
  add: (path: string, name: string) =>
    command<InstanceRecord>("instance_add", { path, name }),
  pick: () => command<InstanceRecord | null>("instance_pick"),
  update: (id: string, name: string, environment: InstanceEnvironment) =>
    command<InstanceRecord>("instance_update", { id, name, environment }),
  remove: (id: string) => command<void>("instance_remove", { id }),
  task: (id: string) => command<ScanTask>("scan_status", { id }),
  cancel: (id: string) => command<boolean>("scan_cancel", { id }),
  report: (id: string) => command<ScanReport | null>("scan_report", { id }),
  mods: (
    id: string,
    search: string,
    offset: number,
    limit = 100,
    filter: ModListFilter | null = null,
  ) => command<ModPage>("mod_list", { id, search, offset, limit, filter }),
  mod: (id: string, artifact: string) =>
    command<ModArtifact>("mod_detail", { id, artifact }),
  configs: (id: string, search: string, offset: number) =>
    command<ConfigPage>("config_list", { id, search, offset, limit: 25 }),
  config: (id: string, document: string) =>
    command<ConfigInspection>("config_detail", { id, document }),
  scan: (id: string, finished: (task: ScanTask) => void) => {
    const channel = new Channel<ScanTask>();
    channel.onmessage = finished;
    return command<ScanTask>("scan_start", { id, onFinished: channel });
  },
};

export function readBootstrapInfo(): Promise<BootstrapInfo> {
  if (!isTauri()) return Promise.reject(new Error("DESKTOP_REQUIRED"));
  return invoke<BootstrapInfo>("bootstrap_info");
}
