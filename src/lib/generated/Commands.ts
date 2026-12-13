// 此文件由 pnpm bindings 生成，请勿手动修改。

export type UiMessage = { key: string, args: { [key in string]: string }, };

export type CommandError = { ui?: UiMessage, code: string, message: string, retryable: boolean, residuals: Array<string>, };

export type OperationNotice = { code: string, target: string, message: string, };

export type ChangeScope = { groupIds: Array<string>, informationHashes: Array<string>, locationsChanged: boolean, directoriesChanged: boolean, revision: number | null, instanceIds: Array<string>, instanceFilesChanged: boolean, fileIds: Array<string>, catalog: boolean, conservative: boolean, };

export type ApplyMode = "append" | "switch";

export type InstanceActionKind = "enable" | "disable" | "copy" | "import" | "group" | "remove";

export type AppendStrategy = "compatible" | "all";

export type OnlineState = "review" | "running" | "completed" | "cancelled" | "failed";

export type OnlineItemState = "compatible" | "incompatible" | "unresolved" | "queryFailed";
