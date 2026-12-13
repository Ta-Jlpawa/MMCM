import { tr } from "../i18n";
import { get, writable } from "svelte/store";
import type { PackImportSettings } from "../generated/Modpack";

const key = "mmcm.modpacks.import.v1";
const toggleFields = ["autoInstallMinecraft", "autoInstallLoader", "autoDownloadJava", "segmentedDownloads"] as const;
export type ModpackImportToggle = (typeof toggleFields)[number];
export const concurrencyOptions = Array.from({ length: 32 }, (_, index) => {
  const value = String(index + 1);
  return { value, label: value };
});
export const modpackImportDefaults: PackImportSettings = {
  autoInstallMinecraft: true,
  autoInstallLoader: true,
  autoDownloadJava: false,
  downloadConcurrency: 12,
  segmentedDownloads: true,
};
function read(): PackImportSettings {
  const result = { ...modpackImportDefaults };
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "null");
    for (const field of toggleFields) {
      if (typeof saved?.[field] === "boolean") result[field] = saved[field];
    }
    const concurrency = saved?.downloadConcurrency;
    if (Number.isInteger(concurrency) && concurrency >= 1 && concurrency <= concurrencyOptions.length)
      result.downloadConcurrency = concurrency;
  } catch {
    /* 缺失或损坏的偏好使用默认值。 */
  }
  return result;
}
export const modpackImportSettings = writable(read());
export const modpackSettingsError = writable("");
function save(value: PackImportSettings) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
    modpackImportSettings.set(value);
    modpackSettingsError.set("");
    return true;
  } catch {
    modpackSettingsError.set(tr("modpacks.couldNotSaveImportSettingsTry"));
    return false;
  }
}
export function setModpackImportSetting(
  field: ModpackImportToggle,
  enabled: boolean,
) {
  return save({ ...get(modpackImportSettings), [field]: enabled });
}
export function setModpackDownloadConcurrency(value: string) {
  if (!concurrencyOptions.some((option) => option.value === value)) return false;
  return save({ ...get(modpackImportSettings), downloadConcurrency: Number(value) });
}
export const resetModpackImportSettings = () =>
  save({ ...modpackImportDefaults });
