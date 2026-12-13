// 此文件由 pnpm bindings 生成，请勿手动修改。

import type { InstanceEnvironment, LoaderKind, ModDeclaration } from './Instances';
import type { UiMessage, ApplyMode, InstanceActionKind, OperationNotice, ChangeScope } from './Commands';

export type LibraryFile = { id: string, name: string, sha256: string, mods: Array<ModDeclaration>, issues: Array<string>, missing: boolean, };

export type GroupEntry = { fileId: string, enabled: boolean, };

export type ModGroup = { id: string, name: string, note: string, loader: LoaderKind, minecraftVersion: string | null, entries: Array<GroupEntry>, };

export type ManagedInstance = { id: string, name: string, directory: string, modsDirectory: string, environment: InstanceEnvironment, };

export type ManagedGameRoot = { id: string, directory: string, isolated: boolean, instanceIds: Array<string>, };

export type LibraryCatalog = { revision: number, libraryRoot: string | null, files: Array<LibraryFile>, groups: Array<ModGroup>, instances: Array<ManagedInstance>, tags: { [key in string]: Array<string> }, gameRoots: Array<ManagedGameRoot>, recentAppends: { [key in string]: AppendRecord }, };

export type InstanceDirectorySnapshot = { revision: number, instances: Array<ManagedInstance>, gameRoots: Array<ManagedGameRoot>, };

export type AppendRecord = { messages: { [key in string]: UiMessage }, id: string, completedAt: number, kind: string, changes: Array<AppendChange>, notes: Array<string>, migration: MigrationSummary | null, };

export type MigrationSummary = { mode: string, source: string, target: string, items: Array<string>, replaced: Array<string>, skipped: Array<string>, bytes: string, };

export type AppendChange = { path: string, before: string | null, after: string | null, };

export type InstanceFile = { path: string, name: string, sha256: string, enabled: boolean, mods: Array<ModDeclaration>, issues: Array<string>, };

export type InstanceFileState = { path: string, enabled: boolean, };

export type LibraryIntent = { "kind": "import", paths: Array<string>, instanceId: string | null, } | { "kind": "deleteFiles", ids: Array<string>, } | { "kind": "replaceFile", id: string, path: string, } | { "kind": "saveGroup", group: ModGroup, } | { "kind": "deleteGroup", id: string, } | { "kind": "copyGroup", id: string, name: string, } | { "kind": "repair", oldId: string, newId: string, groupId: string | null, } | { "kind": "tags", modId: string, tags: Array<string>, } | { "kind": "saveInstance", instance: ManagedInstance, importMods: boolean, } | { "kind": "removeInstance", id: string, } | { "kind": "deleteInstance", id: string, directory: string, } | { "kind": "addGameRoot", path: string, isolated: boolean, } | { "kind": "scanGameRoot", id: string, } | { "kind": "removeGameRoot", id: string, } | { "kind": "libraryRoot", path: string, } | { "kind": "apply", instanceId: string, groupId: string | null, fileIds: Array<string>, mode: ApplyMode, } | { "kind": "setInstanceStates", instanceId: string, files: Array<InstanceFileState>, } | { "kind": "instanceAction", instanceId: string, paths: Array<string>, action: InstanceActionKind, targetId: string | null, groupName: string | null, groupEnvironment: InstanceEnvironment | null, };

export type LibraryPreview = { messages: { [key in string]: UiMessage }, id: string, changes: Array<string>, notices: Array<string>, excluded: Array<string>, blockers: Array<string>, compatibility: Array<string>, skippedItems: Array<OperationNotice>, conflicts: Array<OperationNotice>, requiresConfirmation: boolean, noChange: boolean, };

export type LibraryOutcome = { ui?: UiMessage, success: boolean, message: string, residualDirectory: string | null, scope: ChangeScope, };
