// 此文件由 pnpm bindings 生成，请勿手动修改。

import type { UiMessage, ChangeScope } from './Commands';

export type MigrationRoot = "instance" | "gameRoot";

export type MigrationMode = "copy" | "move";

export type MigrationItem = { id: string, category: string, name: string, error: string | null, };

export type MigrationDiscovery = { id: string, directory: string, items: Array<MigrationItem>, notices: Array<string>, };

export type MigrationRequest = { discoveryId: string, targetId: string, targetRoot: MigrationRoot, mode: MigrationMode, itemIds: Array<string>, };

export type MigrationPreview = { id: string, source: string, target: string, conflicts: Array<string>, skipped: Array<string>, items: Array<string>, bytes: string, files: number, };

export type MigrationEstimate = { bytes: string, files: number, skipped: Array<string>, };

export type MigrationProgress = { ui?: UiMessage, active: boolean, phase: string, bytes: string, totalBytes: string, completed: number, total: number, };

export type MigrationOutcome = { success: boolean, message: string, skipped: Array<string>, residuals: Array<string>, scope: ChangeScope, };
