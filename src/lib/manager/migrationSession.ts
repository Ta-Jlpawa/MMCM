import { invoke } from "@tauri-apps/api/core";

// 读操作与释放串行，避免关闭后立即重开时与上一会话的统计争用。
let pending: Promise<unknown> = Promise.resolve();
export function migrationSession<T>(
  command:
    | "migration_discover"
    | "migration_estimate"
    | "migration_prepare"
    | "migration_release",
  args: Record<string, unknown>,
): Promise<T> {
  const result = pending.then(() => invoke<T>(command, args));
  pending = result.catch(() => {});
  return result;
}
