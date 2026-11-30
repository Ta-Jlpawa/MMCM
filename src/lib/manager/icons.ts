import { manager } from "./api";
import { writable } from "svelte/store";
export const iconRevision = writable(0);

const cache = new Map<string, Promise<string | null>>();
const queue = new Map<string, (url: string | null) => void>();
let running = false;

async function drain() {
  if (running) return;
  running = true;
  while (queue.size) {
    const batch = [...queue.entries()].slice(0, 32);
    batch.forEach(([hash]) => queue.delete(hash));
    try {
      const icons = await manager.icons(batch.map(([hash]) => hash));
      for (const [hash, resolve] of batch) {
        const bytes = icons[hash];
        let url: string | null = null;
        if (bytes?.length) {
          let binary = "";
          for (let offset = 0; offset < bytes.length; offset += 8192) {
            binary += String.fromCharCode(
              ...bytes.slice(offset, offset + 8192),
            );
          }
          url = `data:image/png;base64,${btoa(binary)}`;
        }
        resolve(url);
      }
    } catch {
      // 图标加载不阻塞列表；后续挂载可重试暂时失败的请求。
      for (const [hash, resolve] of batch) {
        cache.delete(hash);
        resolve(null);
      }
    }
    while (cache.size > 256) cache.delete(cache.keys().next().value!);
  }
  running = false;
}

export function loadIcon(hash: string) {
  if (!/^[a-f0-9]{64}$/.test(hash)) return Promise.resolve(null);
  let result = cache.get(hash);
  if (!result) {
    result = new Promise<string | null>((resolve) => queue.set(hash, resolve));
    cache.set(hash, result);
    setTimeout(() => void drain(), 0);
  }
  return result;
}

export function clearIconMemory() {
  cache.clear();
  iconRevision.update((value) => value + 1);
}
