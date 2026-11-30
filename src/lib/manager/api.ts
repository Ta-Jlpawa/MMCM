import { invoke } from "@tauri-apps/api/core";
import type {
  LibraryCatalog,
  LibraryIntent,
  LibraryPreview,
  LibraryOutcome,
  InstanceFile,
  InstanceDirectorySnapshot,
  ModGroup,
  AppendRecord,
} from "../generated/Library";
import type { InstanceEnvironment } from "../generated/Instances";
export const manager = {
  instanceSummary: () =>
    invoke<InstanceDirectorySnapshot>("library_instance_summary"),
  groupDetails: (id: string) =>
    invoke<ModGroup | null>("library_group_details", { id }),
  recentRecord: (id: string) =>
    invoke<AppendRecord | null>("library_recent_record", { id }),
  minecraftMatches: (version: string) =>
    invoke<string[]>("library_minecraft_matches", { version }),
  icons: (hashes: string[]) =>
    invoke<Record<string, number[] | null>>("library_icons", { hashes }),
  catalog: (refresh = true) =>
    invoke<LibraryCatalog>("library_catalog", { refresh }),
  preview: (intent: LibraryIntent) =>
    invoke<LibraryPreview>("library_preview", { intent }),
  execute: (id: string, force: boolean) =>
    invoke<LibraryOutcome>("library_execute", { id, force }),
  files: (id: string, refresh = false) =>
    invoke<InstanceFile[]>("library_instance_files", { id, refresh }),
  counts: (ids?: string[]) =>
    invoke<Record<string, number | null>>("library_instance_counts", { ids }),
  detect: (path: string) =>
    invoke<InstanceEnvironment>("library_detect", { path }),
  locations: () => invoke<[string, string[]]>("library_locations"),
  pick: (directory = false) => invoke<string[]>("library_pick", { directory }),
  open: (id: string | null, mods = false) =>
    invoke<void>("library_open_folder", { id, mods }),
};
