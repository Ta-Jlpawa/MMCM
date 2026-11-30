// 此文件由 pnpm bindings 生成，请勿手动修改。

export type OperationState = "planned" | "prepared" | "applying" | "completed" | "cancelled" | "failed" | "recoveryRequired";

export type OperationKind = "apply" | "restore";

export type OperationRecord = { id: string, kind: OperationKind, parentOperationId: string | null, state: OperationState, instanceRoot: string, relativePath: string, sourceSha256: string, candidateSha256: string, snapshotRelativePath: string | null, createdAtUnixMs: string, errorCode: string | null, };

export type CommitDisposition = "completed" | "noChange" | "cancelled";

export type CommitOutcome = { disposition: CommitDisposition, operation: OperationRecord | null, };

export type RecoveryStatus = "originalPresent" | "applied" | "externalChange" | "missing" | "unavailable" | "rootChanged" | "busy";

export type RecoveryInspection = { operation: OperationRecord, status: RecoveryStatus, snapshotValid: boolean, };
