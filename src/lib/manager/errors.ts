import { message as uiText } from "../i18n/messages";
import { tr } from "../i18n";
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
      uiText(error.message, error.ui),
      ...(error.residuals || []).map((p) => tr("common.retainedAt", { path: p })),
    ].join("\n");
  }
  return uiText(error instanceof Error ? error.message : String(error));
}
