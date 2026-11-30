// 此文件由 pnpm bindings 生成，请勿手动修改。

import type { OperationState } from './Operations';

export type ModAction = "import" | "remove" | "copy" | "move" | "enable" | "disable" | "replace" | "restore";

export type ModOperationRequest = { action: ModAction, instanceId: string, artifactId: string | null, targetInstanceId: string | null, sourceFile: string | null, restoreOperationId: string | null, };

export type ImpactLevel = "block" | "unknown" | "notice";

export type ModImpact = { code: string, level: ImpactLevel, message: string, };

export type FileStep = { instanceId: string, instanceRoot: string, rootIdentity: string, relativePath: string, beforeSha256: string | null, afterSha256: string | null, beforeSize: string, afterSize: string, snapshot: string | null, applied: boolean, };

export type ModOperationPreview = { id: string, action: ModAction, steps: Array<FileStep>, affectedModIds: Array<string>, impacts: Array<ModImpact>, snapshotBytes: string, noChange: boolean, };

export type FileOperationRecord = { id: string, schemaVersion: number, action: ModAction, state: OperationState, steps: Array<FileStep>, parentOperationId: string | null, restoredBy: string | null, errorCode: string | null, createdAtUnixMs: string, noChange: boolean, };
