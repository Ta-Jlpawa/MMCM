import { tr } from "../i18n";
import { writable } from "svelte/store";
import bundled from "./minecraft-versions.json";

export type MinecraftVersion = { id: string; type: string };
const endpoint =
  "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const cacheKey = "mmcm.minecraft.official-versions.v1";
const limit = 2 * 1024 * 1024;
function parseVersions(value: unknown): MinecraftVersion[] {
  if (
    !value ||
    typeof value !== "object" ||
    !("versions" in value) ||
    !Array.isArray(value.versions) ||
    !value.versions.length ||
    value.versions.length > 10000
  )
    throw Error(tr("settings.invalidVersionListFormat"));
  const versions: MinecraftVersion[] = [];
  const ids = new Set<string>();
  for (const item of value.versions) {
    if (
      !item ||
      typeof item.id !== "string" ||
      !item.id ||
      item.id.length > 128 ||
      /[\x00-\x1f]/.test(item.id) ||
      !["release", "snapshot", "old_beta", "old_alpha"].includes(item.type)
    )
      throw Error(tr("settings.invalidVersionEntry"));
    if (!ids.has(item.id)) {
      ids.add(item.id);
      versions.push({ id: item.id, type: item.type });
    }
  }
  return versions;
}
let initial = parseVersions(bundled);
let checkedAt = 0;
import type { TranslationKey } from "../i18n/types";
let source: TranslationKey = "settings.builtInVersionList";
try {
  const saved = localStorage.getItem(cacheKey);
  if (saved && saved.length <= limit) {
    const cached = JSON.parse(saved);
    initial = parseVersions(cached);
    if (typeof cached.checkedAt === "number") checkedAt = cached.checkedAt;
    source = "settings.cachedVersionList";
  }
} catch {
  /* 损坏缓存使用随程序附带的官方快照。 */
}

export const minecraftVersions = writable(initial);
export const versionListStatus = writable<TranslationKey>(source);
export const versionsLoading = writable(false);
const developmentKey = "mmcm.minecraft.show-development";
export const versionPreferencesError = writable("");
function readDevelopmentPreference() {
  try {
    return localStorage.getItem(developmentKey) === "true";
  } catch {
    return false;
  }
}
export const showDevelopmentVersions = writable(readDevelopmentPreference());
export function setShowDevelopmentVersions(enabled: boolean) {
  showDevelopmentVersions.set(enabled);
  versionPreferencesError.set("");
  try {
    localStorage.setItem(developmentKey, String(enabled));
    return true;
  } catch {
    versionPreferencesError.set(
      tr("settings.versionPreferencesAppliedButCouldNot"),
    );
    return false;
  }
}
let pending: Promise<void> | null = null;
let attempted = false;

export function updateMinecraftVersions(force = false): Promise<void> {
  if (pending) return pending;
  if (
    !force &&
    (attempted ||
      (Date.now() >= checkedAt && Date.now() - checkedAt < 86400000))
  )
    return Promise.resolve();
  attempted = true;
  versionsLoading.set(true);
  pending = (async () => {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 8000);
    try {
      const response = await fetch(endpoint, {
        credentials: "omit",
        redirect: "error",
        cache: "no-cache",
        signal: controller.signal,
      });
      if (!response.ok || !response.body) throw Error(tr("settings.versionListUnavailable"));
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let text = "",
        size = 0;
      while (true) {
        const chunk = await reader.read();
        if (chunk.done) break;
        size += chunk.value.byteLength;
        if (size > limit) {
          await reader.cancel();
          throw Error(tr("settings.versionListTooLarge"));
        }
        text += decoder.decode(chunk.value, { stream: true });
      }
      const versions = parseVersions(JSON.parse(text + decoder.decode()));
      minecraftVersions.set(versions);
      checkedAt = Date.now();
      versionListStatus.set("settings.versionListUpdated");
      try {
        localStorage.setItem(cacheKey, JSON.stringify({ versions, checkedAt }));
      } catch {
        versionListStatus.set("settings.versionListUpdatedButTheCache");
      }
    } catch {
      versionListStatus.set("settings.updateUnavailableUsingTheLocalVersion");
    } finally {
      clearTimeout(timeout);
      versionsLoading.set(false);
      pending = null;
    }
  })();
  return pending;
}
