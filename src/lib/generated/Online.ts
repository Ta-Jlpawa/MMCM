// 此文件由 pnpm bindings 生成，请勿手动修改。

import type { InstanceEnvironment, ModDeclaration, LoaderKind } from './Instances';
import type { LibraryPreview, LibraryOutcome } from './Library';
import type { UiMessage, OnlineState, OnlineItemState, AppendStrategy, CommandError } from './Commands';

export type ModPlatform = "modrinth" | "curseforge";

export type ProjectRef = { platform: ModPlatform, projectId: string, };

export type FileRef = { platform: ModPlatform, projectId: string, fileId: string, };

export type SourcePolicy = { "kind": "auto" } | { "kind": "platform", platform: ModPlatform, projectId: string | null, fileId: string | null, };

export type ChecksumAlgorithm = "sha512" | "sha1";

export type FileChecksum = { algorithm: ChecksumAlgorithm, value: string, };

export type PlatformSettingsStatus = { configured: boolean, busy: boolean, state: string, message: string, };

export type DownloadSource = "mcim" | "modrinth" | "curseforge";

export type DownloadSources = { modrinth: boolean, mcim: boolean, curseforge: boolean, priority: [DownloadSource, DownloadSource, DownloadSource], };

export type OnlineDependency = { platform: ModPlatform, projectId: string | null, versionId: string | null, kind: string, };

export type RemoteFile = { filename: string, url: string, sha512: string, checksum: FileChecksum | null, size: number, primary: boolean, };

export type RemoteVersion = { platform: ModPlatform, projectId: string, versionId: string, version: string, channel: string, gameVersions: Array<string>, loaders: Array<string>, dependencies: Array<OnlineDependency>, files: Array<RemoteFile>, };

export type OnlineProject = { platform: ModPlatform, id: string, title: string, description: string, };

export type FileOnlineInfo = { platform: ModPlatform, sha256: string, projectId: string | null, project: OnlineProject | null, display: ModInformation | null, manual: boolean, exact: RemoteVersion | null, updatedAt: number, };

export type ModInformation = { name: string, version: string, minecraft: Array<string>, loaders: Array<LoaderKind>, description: string, };

export type OnlineCandidate = { platform: ModPlatform | null, id: string, name: string, version: string, channel: string, origin: string, comparable: boolean, bytes: number, };

export type OnlineItem = { error: CommandError | null, id: string, name: string, sha256: string, mods: Array<ModDeclaration>, enabled: boolean, dependency: boolean, status: OnlineItemState, message: string, info: FileOnlineInfo | null, projects: Array<OnlineProject>, candidates: Array<OnlineCandidate>, selected: string | null, };

export type OnlineTask = { ui?: UiMessage, informationHashes: Array<string>, id: string, revision: number, kind: string, state: OnlineState, phase: string, targetName: string | null, environment: InstanceEnvironment | null, items: Array<OnlineItem>, warnings: Array<string>, processed: number, total: number, downloaded: number, downloadTotal: number, downloadsCompleted: number, downloadsTotal: number, error: CommandError | null, preview: LibraryPreview | null, outcome: LibraryOutcome | null, };

export type OnlineProgress = { ui?: UiMessage, id: string, revision: number, state: OnlineState, phase: string, processed: number, total: number, downloaded: number, downloadTotal: number, downloadsCompleted: number, downloadsTotal: number, };

export type OnlineRequest = { "kind": "groupAppend", targetId: string, groupId: string, } | { "kind": "libraryAppend", targetId: string, fileIds: Array<string>, } | { "kind": "enrich", instanceId: string | null, files: Array<string>, refresh: boolean, } | { "kind": "copy", sourceId: string, targetId: string, paths: Array<string>, };

export type OnlineAction = { "kind": "apply", mode: AppendStrategy, } | { "kind": "finish" } | { "kind": "find" } | { "kind": "search", platform: ModPlatform, itemId: string, query: string, } | { "kind": "bind", itemId: string, project: ProjectRef, } | { "kind": "unbind", itemId: string, } | { "kind": "source", itemId: string, source: SourcePolicy, } | { "kind": "choose", itemId: string, candidateId: string | null, };
