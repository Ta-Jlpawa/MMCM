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
    throw Error("官方版本列表格式无效");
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
      throw Error("官方版本条目无效");
    if (!ids.has(item.id)) {
      ids.add(item.id);
      versions.push({ id: item.id, type: item.type });
    }
  }
  return versions;
}
let initial = parseVersions(bundled);
let checkedAt = 0;
let source = "内置官方版本列表";
try {
  const saved = localStorage.getItem(cacheKey);
  if (saved && saved.length <= limit) {
    const cached = JSON.parse(saved);
    initial = parseVersions(cached);
    if (typeof cached.checkedAt === "number") checkedAt = cached.checkedAt;
    source = "已缓存官方版本列表";
  }
} catch {
  /* 损坏缓存使用随程序附带的官方快照。 */
}

export const minecraftVersions = writable(initial);
export const versionListStatus = writable(source);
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
      "版本显示设置已应用，但无法保存，下次启动可能恢复默认。",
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
      if (!response.ok || !response.body) throw Error("版本列表不可用");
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
          throw Error("版本列表过大");
        }
        text += decoder.decode(chunk.value, { stream: true });
      }
      const versions = parseVersions(JSON.parse(text + decoder.decode()));
      minecraftVersions.set(versions);
      checkedAt = Date.now();
      versionListStatus.set("官方版本列表已更新");
      try {
        localStorage.setItem(cacheKey, JSON.stringify({ versions, checkedAt }));
      } catch {
        versionListStatus.set("官方版本列表已更新，本次未能保存缓存");
      }
    } catch {
      versionListStatus.set("暂时无法更新，继续使用本地官方版本列表");
    } finally {
      clearTimeout(timeout);
      versionsLoading.set(false);
      pending = null;
    }
  })();
  return pending;
}
