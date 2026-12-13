// 此文件由 pnpm bindings 生成，请勿手动修改。

import type { LoaderKind } from './Instances';
import type { FileRef } from './Online';
import type { UiMessage, ChangeScope, CommandError } from './Commands';

export type PackEstimate = { files: number, bytes: number, };

export type PackPicker = "import" | "output" | "java" | "replacement";

export type PackSelection = { handle: string, path: string, exists: boolean, };

export type PackFormat = "modrinth" | "curseforge";

export type PackModMode = "embedded" | "references" | "preferReferences";

export type EnvironmentSpec = { minecraft: string, loader: LoaderKind, loaderVersion: string, };

export type PackMetadata = { name: string, version: string, author: string, summary: string, };

export type PackHashes = { sha1: string | null, sha256: string | null, sha512: string | null, };

export type PackFileSource = { "kind": "embedded", entryIndex: number, } | { "kind": "public", urls: Array<string>, hashes: PackHashes, } | { "kind": "platform", reference: FileRef, };

export type PackFile = { id: string, path: string, source: PackFileSource, size: number | null, required: boolean, isMod: boolean, layer: number, };

export type PackDefinition = { format: PackFormat, metadata: PackMetadata, environment: EnvironmentSpec, archiveSha256: string, files: Array<PackFile>, warnings: Array<string>, };

export type PackEntry = { id: string, path: string, category: string, directory: boolean, selected: boolean, bytes: number, required: boolean, enabled: boolean, };

export type PackEntryPage = { entries: Array<PackEntry>, total: number, };

export type PackInspectRequest = { "kind": "import", selection: string, } | { "kind": "instance", instanceId: string, } | { "kind": "group", groupId: string, };

export type PackInspection = { id: string, revision: number, importing: boolean, format: PackFormat, metadata: PackMetadata, environment: EnvironmentSpec, sourceDirectory: string | null, sharedDirectory: boolean, selected: number, bytes: number, warnings: Array<string>, blockers: Array<string>, };

export type PackExecuteOptions = { "kind": "import", rootId: string, directoryId: string, name: string, optionalIds: Array<string>, javaSelection: string | null, settings: PackImportSettings, } | { "kind": "export", outputSelection: string, format: PackFormat, metadata: PackMetadata, environment: EnvironmentSpec, mode: PackModMode, selectedIds: Array<string>, overwrite: boolean, };

export type PackImportSettings = { autoInstallMinecraft: boolean, autoInstallLoader: boolean, autoDownloadJava: boolean, downloadConcurrency: number, segmentedDownloads: boolean, };

export type PackState = "inspecting" | "ready" | "installing" | "acquiring" | "awaitingDecision" | "committing" | "packing" | "verifying" | "completed" | "failed" | "cancelling" | "cancelled";

export type MissingPackMod = { id: string, name: string, version: string | null, reference: FileRef | null, path: string, hashes: PackHashes, required: boolean, reasonCode: string, reason: string, };

export type JavaDownloadOffer = { major: number, release: string, source: string, destination: string, bytes: number, };

export type PackQuestion = { "kind": "export", warnings: Array<string>, files: number, bytes: number, output: string, overwrite: boolean, } | { "kind": "java", offer: JavaDownloadOffer, } | { "kind": "environment", issue: CommandError, repairable: boolean, } | { "kind": "files", missing: Array<MissingPackMod>, errors: Array<CommandError>, replaceableIds: Array<string>, };

export type PackDecision = { "kind": "export" } | { "kind": "retry" } | { "kind": "skipEnvironment" } | { "kind": "repairEnvironment" } | { "kind": "downloadJava" } | { "kind": "skipJava" } | { "kind": "useJava", selection: string, } | { "kind": "files", skipIds: Array<string>, replacements: { [key in string]: string }, };

export type PackOutcome = { instanceId: string | null, output: string | null, javaPath: string | null, skippedMods: Array<MissingPackMod>, warnings: Array<string>, residuals: Array<string>, scope: ChangeScope, };

export type PackDownloadProgress = { activeFiles: Array<string>, doneBytes: number, totalBytes: number | null, };

export type PackProgress = { ui?: UiMessage, id: string, revision: number, state: PackState, phase: string, currentFile: string | null, doneBytes: number, totalBytes: number | null, download: PackDownloadProgress | null, completedFiles: number, totalFiles: number, question: PackQuestion | null, error: CommandError | null, outcome: PackOutcome | null, };
