import { tr, setLanguage } from "../i18n";
import { isTauri } from "@tauri-apps/api/core";
import { Effect, getCurrentWindow } from "@tauri-apps/api/window";
import { get, writable } from "svelte/store";
import { setShowDevelopmentVersions } from "./minecraftVersions";
import { resetModpackImportSettings } from "./modpackSettings";
import { resetDownloadSources } from "./online";

const preferenceKey = "mmcm.appearance.glass";
const colorModeKey = "mmcm.appearance.colorMode";
export type ColorMode = "system" | "light" | "dark";
export const appearanceDefaults = {
  glass: true,
  backgroundOpacity: 64,
  colorMode: "system",
} as const;
function readColorMode(): ColorMode {
  try {
    const stored = localStorage.getItem(colorModeKey);
    if (stored === "light" || stored === "dark") return stored;
  } catch {
    /* 无法读取时沿用系统外观。 */
  }
  return appearanceDefaults.colorMode;
}
function readPreference() {
  try {
    return localStorage.getItem(preferenceKey) !== "false";
  } catch {
    return appearanceDefaults.glass;
  }
}

export const glassEnabled = writable(readPreference());
export const appearanceBusy = writable(false);
export const appearanceError = writable("");
export const colorMode = writable<ColorMode>(readColorMode());
const systemDark = window.matchMedia("(prefers-color-scheme: dark)");
function applyColorMode(mode: ColorMode) {
  document.documentElement.dataset.colorScheme =
    mode === "system" ? (systemDark.matches ? "dark" : "light") : mode;
}
colorMode.subscribe(applyColorMode);
systemDark.addEventListener("change", () => applyColorMode(get(colorMode)));

export function setColorMode(mode: ColorMode) {
  appearanceError.set("");
  colorMode.set(mode);
  try {
    localStorage.setItem(colorModeKey, mode);
    return true;
  } catch {
    appearanceError.set(tr("settings.appearanceAppliedButCouldNotBe"));
    return false;
  }
}
const opacityKey = "mmcm.appearance.opacity";
function readOpacity() {
  try {
    const stored = localStorage.getItem(opacityKey);
    const value =
      stored === null ? appearanceDefaults.backgroundOpacity : Number(stored);
    return Number.isFinite(value)
      ? Math.min(100, Math.max(35, value))
      : appearanceDefaults.backgroundOpacity;
  } catch {
    return appearanceDefaults.backgroundOpacity;
  }
}
export const backgroundOpacity = writable(readOpacity());
backgroundOpacity.subscribe((value) =>
  document.documentElement.style.setProperty(
    "--background-alpha",
    String(value / 100),
  ),
);
export function setBackgroundOpacity(value: number, persist = true) {
  if (!Number.isFinite(value)) return false;
  const bounded = Math.round(Math.min(100, Math.max(35, value)));
  backgroundOpacity.set(bounded);
  if (persist) {
    try {
      localStorage.setItem(opacityKey, String(bounded));
    } catch {
      appearanceError.set(tr("settings.opacityAppliedButCouldNotBe"));
      return false;
    }
  }
  return true;
}
glassEnabled.subscribe((enabled) => {
  document.documentElement.classList.toggle("glass", enabled);
});

async function applyNative(enabled: boolean) {
  if (!isTauri()) return;
  const window = getCurrentWindow();
  if (enabled) {
    await window.setEffects({ effects: [Effect.Acrylic] });
  } else {
    await window.clearEffects();
  }
}

export async function setGlass(enabled: boolean, persist = true) {
  if (get(appearanceBusy)) return false;
  appearanceBusy.set(true);
  appearanceError.set("");
  const previous = get(glassEnabled);
  try {
    // 关闭时先遮住透明底层，开启时先准备系统背景。
    if (!enabled) glassEnabled.set(false);
    await applyNative(enabled);
    glassEnabled.set(enabled);
    if (persist) {
      try {
        localStorage.setItem(preferenceKey, String(enabled));
      } catch {
        appearanceError.set(
          tr("settings.appearanceAppliedButCouldNotBeLabel"),
        );
        return false;
      }
    }
    return true;
  } catch {
    glassEnabled.set(persist ? previous : false);
    appearanceError.set(tr("settings.couldNotApplyTheWindowBackground"));
    return false;
  } finally {
    appearanceBusy.set(false);
  }
}

export function initializeAppearance() {
  return setGlass(get(glassEnabled), false);
}

// 只登记可恢复的偏好；文件路径和业务数据不会进入重置列表。
export const resettableSettings = {
  language: () => setLanguage("system"),
  colorMode: () => setColorMode(appearanceDefaults.colorMode),
  glass: () => setGlass(appearanceDefaults.glass),
  backgroundOpacity: () =>
    setBackgroundOpacity(appearanceDefaults.backgroundOpacity),
  showDevelopmentVersions: () => setShowDevelopmentVersions(false),
  modpackImport: resetModpackImportSettings,
  downloadSources: resetDownloadSources,
};
export async function resetAllSettings() {
  for (const reset of Object.values(resettableSettings)) {
    if (!(await reset())) return false;
  }
  return true;
}
