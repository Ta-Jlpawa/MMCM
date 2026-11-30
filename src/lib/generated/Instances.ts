// 此文件由 pnpm bindings 生成，请勿手动修改。

import type { ConfigFormat } from './Config';

export type LoaderKind = "vanilla" | "neoForge" | "fabric" | "forge" | "unknown";

export type RuntimeSide = "client" | "server" | "unknown";

export type InstanceEnvironment = { minecraftVersion: string | null, loader: LoaderKind, loaderVersion: string | null, side: RuntimeSide, manual: boolean, evidence: Array<string>, };

export type InstanceRecord = { id: string, name: string, gameDirectory: string, physicalIdentity: string, environment: InstanceEnvironment, sharedInstanceIds: Array<string>, scannedAt: string | null, artifactCount: number, configCount: number, warningCount: number, readOnly: boolean, };

export type ModDependency = { id: string, constraint: string, kind: string, side: string, };

export type ModDeclaration = { id: string, name: string, version: string | null, loader: LoaderKind, authors: Array<string>, description: string | null, dependencies: Array<ModDependency>, provides: Array<string>, environment: string, metadataEntry: string, nestedPath: string | null, contentSha256: string, };

export type ModArtifact = { enabled: boolean, id: string, relativePath: string, sha256: string | null, sizeBytes: string, source: string, mods: Array<ModDeclaration>, issues: Array<string>, };

export type ModSummary = { enabled: boolean, id: string, relativePath: string, names: Array<string>, modIds: Array<string>, versions: Array<string>, declarationCount: number, nestedCount: number, issues: Array<string>, };

export type ConfigScope = "instance" | "defaultTemplate";

export type ConfigSummary = { id: string, relativePath: string, format: ConfigFormat, scope: ConfigScope, sizeBytes: string, issues: Array<string>, };

export type ScanReport = { detectedEnvironment: InstanceEnvironment, artifactCount: number, declarationCount: number, configCount: number, warnings: Array<string>, };

export type ScanState = "running" | "completed" | "cancelled" | "failed";

export type ScanTask = { id: string, instanceId: string, state: ScanState, phase: string, processed: number, total: number, report: ScanReport | null, errorCode: string | null, };

export type ModPage = { items: Array<ModSummary>, total: number, };

export type ModListFilter = { enabled: boolean | null, warnings: boolean | null, loader: LoaderKind | null, };

export type ConfigPage = { items: Array<ConfigSummary>, total: number, };
