import type { InstanceFile } from "../generated/Library";
import { formatError } from "./errors";

export function createInstanceBrowser(
  read: (id: string, refresh: boolean) => Promise<InstanceFile[]>,
  readCounts: (ids?: string[]) => Promise<Record<string, number | null>>,
) {
  // IPC 返回完整的只读快照；刷新时整体替换，避免为每条声明建立响应式代理。
  let files = $state.raw<InstanceFile[]>([]),
    loading = $state(false),
    error = $state("");
  let counts = $state<Record<string, number | null>>({});
  const cache = new Map<string, InstanceFile[]>(),
    requests = new Map<string, Promise<InstanceFile[]>>(),
    requestVersions = new Map<string, number>();
  let activeId = "";
  const countRequests = new Map<string, Promise<Record<string, number | null>>>();
  let generation = 0,
    cacheGeneration = 0,
    countsGeneration = 0;
  return {
    get files() {
      return files;
    },
    get loading() {
      return loading;
    },
    get error() {
      return error;
    },
    get counts() {
      return counts;
    },
    close(clear = false) {
      generation++;
      activeId = "";
      loading = false;
      error = "";
      if (clear) files = [];
    },
    invalidate(ids?: string[]) {
      countsGeneration++;
      if (!ids || ids.includes(activeId)) {
        generation++;
        loading = false;
      }
      if (ids)
        for (const id of ids) {
          cache.delete(id);
          requests.delete(id);
          requestVersions.set(id, (requestVersions.get(id) || 0) + 1);
        }
      else {
        cacheGeneration++;
        cache.clear();
        requests.clear();
        requestVersions.clear();
      }
    },
    async refreshCounts(ids?: string[]) {
      const token = countsGeneration;
      const key = `${token}:${ids ? [...new Set(ids)].sort().join(",") : "*"}`;
      let request = countRequests.get(key);
      if (!request) {
        request = readCounts(ids);
        countRequests.set(key, request);
      }
      try {
        const next = await request;
        if (token === countsGeneration) counts = ids ? { ...counts, ...next } : next;
      } catch {
        /* 保留已有计数，不阻塞列表。 */
      } finally {
        if (countRequests.get(key) === request) countRequests.delete(key);
      }
    },
    async open(id: string, refresh = false): Promise<InstanceFile[] | null> {
      if (refresh) countsGeneration++;
      activeId = id;
      const token = ++generation,
        version = cacheGeneration;
      files = cache.get(id) || [];
      loading = true;
      error = "";
      let request = requests.get(id);
      if (!request || refresh) {
        requestVersions.set(id, (requestVersions.get(id) || 0) + 1);
        request = read(id, refresh);
        requests.set(id, request);
      }
      const requestVersion = requestVersions.get(id);
      try {
        const next = await request;
        if (
          version !== cacheGeneration ||
          requestVersions.get(id) !== requestVersion
        )
          return null;
        cache.delete(id);
        cache.set(id, next);
        if (cache.size > 4) cache.delete(cache.keys().next().value!);
        counts[id] = next.length;
        if (token !== generation) return null;
        files = next;
        return next;
      } catch (e) {
        if (token === generation) error = formatError(e);
        return null;
      } finally {
        if (requests.get(id) === request) requests.delete(id);
        if (token === generation) loading = false;
      }
    },
  };
}
