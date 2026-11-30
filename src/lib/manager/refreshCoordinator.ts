import type { ChangeScope } from "../generated/Commands";
import { refreshOnlineInformation } from "./online";

// 变更范围由后端提供；缺失范围和回退不完整时保守失效，备注/记录不清空图标。
export function invalidateChanges(
  scope: ChangeScope | undefined,
  browser: { invalidate: (ids?: string[]) => void },
) {
  if (!scope || scope.conservative) {
    browser.invalidate();
    refreshOnlineInformation();
    return;
  }
  if (scope.instanceFilesChanged && scope.instanceIds.length)
    browser.invalidate(scope.instanceIds);
  if (scope.informationHashes.length) refreshOnlineInformation(scope.informationHashes);
}
