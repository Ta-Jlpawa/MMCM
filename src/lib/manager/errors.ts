import type { CommandError } from "../generated/Commands";

export function isCommandError(error: unknown): error is CommandError {
  return (
    !!error &&
    typeof error === "object" &&
    "message" in error &&
    typeof error.message === "string"
  );
}
export function formatError(error: unknown): string {
  if (isCommandError(error)) {
    return [
      error.message,
      ...(error.residuals || []).map((p) => `保留位置：${p}`),
    ].join("\n");
  }
  return error instanceof Error ? error.message : String(error);
}
