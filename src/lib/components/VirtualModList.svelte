<script lang="ts">
  import { tooltip } from "./tooltip";
  import { onMount, onDestroy, untrack } from "svelte";
  import { desktop } from "../desktop";
  import { errorLabel, issueLabel } from "../i18n/instances";
  import type { ModSummary, ModListFilter } from "../generated/Instances";
  let {
    instanceId,
    revision,
    search,
    filter,
    selectedId = "",
    disabled = false,
    onselect,
  }: {
    instanceId: string;
    revision: string | null;
    search: string;
    filter: ModListFilter;
    selectedId?: string;
    disabled?: boolean;
    onselect: (id: string) => void;
  } = $props();
  const rowHeight = 84;
  const pageSize = 100;
  const cachePages = 5;
  let viewport: HTMLDivElement;
  let height = $state(400);
  let scroll = $state(0);
  let total = $state(0);
  let pages = $state(new Map<number, ModSummary[]>());
  let loading = $state(true);
  let error = $state("");
  let cursor = $state(-1);
  let requestTick = $state(0);
  let epoch = 0;
  let destroyed = false;
  const pending = new Map<number, Promise<void>>();
  const start = $derived(Math.max(0, Math.floor(scroll / rowHeight) - 5));
  const end = $derived(
    Math.min(total, Math.ceil((scroll + height) / rowHeight) + 5),
  );
  const rows = $derived(
    Array.from({ length: Math.max(0, end - start) }, (_, i) => ({
      index: start + i,
      item: pages.get(Math.floor((start + i) / pageSize) * pageSize)?.[
        (start + i) % pageSize
      ],
    })),
  );
  const active = $derived(
    cursor >= start && cursor < end
      ? pages.get(Math.floor(cursor / pageSize) * pageSize)?.[cursor % pageSize]
      : undefined,
  );
  const cacheCount = $derived(
    [...pages.values()].reduce((n, items) => n + items.length, 0),
  );

  onMount(() => {
    const observer = new ResizeObserver((entries) => {
      height = entries[0].contentRect.height;
    });
    observer.observe(viewport);
    return () => observer.disconnect();
  });
  onDestroy(() => {
    destroyed = true;
    epoch++;
  });
  $effect(() => {
    const key = `${instanceId}|${revision}|${search}|${JSON.stringify(filter)}`;
    void key;
    const current = ++epoch;
    pages = new Map();
    total = 0;
    scroll = 0;
    cursor = -1;
    error = "";
    loading = true;
    viewport.scrollTop = 0;
    untrack(() => {
      void load(0, current);
    });
  });
  $effect(() => {
    void requestTick;
    if (loading && !error) void load(0, epoch);
    if (total && !error) {
      const first = Math.floor(start / pageSize) * pageSize;
      const last = Math.floor(Math.max(start, end - 1) / pageSize) * pageSize;
      for (let offset = first; offset <= last; offset += pageSize)
        void load(offset, epoch);
      if (pages.has(first) && pages.has(last) && last + pageSize < total)
        void load(last + pageSize, epoch);
    }
  });
  async function load(offset: number, current: number): Promise<void> {
    if (pages.has(offset)) return;
    if (pending.has(offset)) return pending.get(offset);
    if (pending.size >= 2) return;
    const id = instanceId,
      query = search,
      criteria = { ...filter };
    const promise = (async () => {
      try {
        const page = await desktop.mods(id, query, offset, pageSize, criteria);
        if (destroyed || current !== epoch) return;
        total = page.total;
        const next = new Map(pages);
        next.set(offset, page.items);
        for (const key of next.keys()) {
          if (next.size <= cachePages) break;
          if (
            key < Math.floor(start / pageSize) * pageSize ||
            key > Math.floor(end / pageSize) * pageSize
          )
            next.delete(key);
        }
        pages = next;
        loading = false;
      } catch (cause) {
        if (!destroyed && current === epoch) {
          error = errorLabel(cause);
          loading = false;
        }
      } finally {
        pending.delete(offset);
        if (!destroyed) requestTick++;
      }
    })();
    pending.set(offset, promise);
    return promise;
  }
  async function navigate(index: number) {
    if (disabled || !total) return;
    cursor = Math.max(0, Math.min(total - 1, index));
    const current = epoch;
    if (cursor * rowHeight < viewport.scrollTop)
      viewport.scrollTop = cursor * rowHeight;
    else if ((cursor + 1) * rowHeight > viewport.scrollTop + height)
      viewport.scrollTop = (cursor + 1) * rowHeight - height;
    scroll = viewport.scrollTop;
    const offset = Math.floor(cursor / pageSize) * pageSize;
    for (
      let attempt = 0;
      attempt < 100 && current === epoch && !destroyed && !error;
      attempt++
    ) {
      await load(offset, current);
      const item = pages.get(offset)?.[cursor % pageSize];
      if (item) {
        onselect(item.id);
        viewport.focus();
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
  }
  function keydown(event: KeyboardEvent) {
    const step = Math.max(1, Math.floor(height / rowHeight));
    const index = {
      ArrowDown: cursor + 1,
      ArrowUp: cursor - 1,
      Home: 0,
      End: total - 1,
      PageDown: cursor + step,
      PageUp: cursor - step,
    }[event.key];
    if (index !== undefined) {
      event.preventDefault();
      void navigate(index);
    }
  }
</script>

<div
  class="virtual-shell"
  data-testid="virtual-mod-list"
  data-total={total}
  data-cache-count={cacheCount}
>
  <div
    bind:this={viewport}
    class="virtual-viewport"
    role="listbox"
    tabindex="0"
    aria-label="模组文件列表，使用方向键或 Home、End 选择"
    aria-activedescendant={active ? `mod-option-${active.id}` : undefined}
    aria-busy={loading || rows.some((row) => !row.item)}
    onkeydown={keydown}
    onscroll={() => {
      scroll = viewport.scrollTop;
    }}
  >
    {#if loading}<p class="empty" role="status">
        正在读取模组清单…
      </p>{:else if error}<div class="empty">
        <p role="alert">{error}</p>
        <button
          onclick={() => {
            error = "";
            void load(Math.floor(start / pageSize) * pageSize, epoch);
          }}>重新查询</button
        >
      </div>{:else if !total}<div class="empty">
        <h2>没有匹配的模组文件</h2>
        <p class="muted">调整筛选条件，或重新扫描实例。</p>
      </div>{:else}
      <div class="virtual-canvas" style:height={`${total * rowHeight}px`}>
        {#each rows as row (row.index)}<div
            class="virtual-position"
            style:transform={`translateY(${row.index * rowHeight}px)`}
            style:height={`${rowHeight}px`}
          >
            {#if row.item}<button
                class="file-row"
                class:selected={selectedId === row.item.id}
                role="option"
                id={`mod-option-${row.item.id}`}
                aria-selected={selectedId === row.item.id}
                aria-posinset={row.index + 1}
                aria-setsize={total}
                tabindex="-1"
                {disabled}
                onclick={() => {
                  cursor = row.index;
                  onselect(row.item!.id);
                }}
                data-testid="mod-row"
              >
                <div>
                  <strong use:tooltip={row.item.names.join(" / ")}
                    >{row.item.names.join(" / ") || "未识别的模组文件"}</strong
                  ><span class="file-path" use:tooltip={row.item.relativePath}
                    >{row.item.relativePath}</span
                  ><small use:tooltip={row.item.modIds.join(" · ")}
                    >{row.item.modIds.slice(0, 4).join(" · ") ||
                      "身份未知"}</small
                  >
                </div>
                <div class="row-meta">
                  <span>{row.item.enabled ? "已启用" : "已禁用"}</span><span
                    use:tooltip={row.item.versions.join(" / ")}
                    >{row.item.versions.join(" / ") || "版本未知"}</span
                  >{#if row.item.issues.length}<small
                      class="warning"
                      use:tooltip={row.item.issues.map(issueLabel).join("、")}
                      >{issueLabel(row.item.issues[0])}</small
                    >{:else if row.item.nestedCount}<small
                      >{row.item.nestedCount} 个嵌套声明</small
                    >{/if}
                </div>
              </button>{:else}<div class="row-placeholder" aria-hidden="true">
                正在读取文件信息…
              </div>{/if}
          </div>{/each}
      </div>
    {/if}
  </div>
  <footer class="list-footer">
    <span
      >{total} 个文件{total
        ? ` · 可见 ${Math.min(total, Math.floor(scroll / rowHeight) + 1)}–${Math.min(total, Math.ceil((scroll + height) / rowHeight))}`
        : ""}</span
    ><small>选中文件查看详情</small>
  </footer>
</div>

<style>
  .virtual-shell {
    height: 100%;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .virtual-viewport {
    flex: 1;
    min-height: 0;
    overflow: auto;
    position: relative;
    contain: layout paint;
  }
  .virtual-canvas {
    position: relative;
    width: 100%;
  }
  .virtual-position {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
  }
  .file-row {
    height: 100%;
    padding: 9px 14px;
    gap: 10px;
    align-items: center;
  }
  .file-row > div:first-child {
    flex: 1;
    overflow: hidden;
    gap: 2px;
  }
  .file-row strong,
  .file-path,
  small,
  .row-meta > span {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .file-row strong {
    display: block;
  }
  .row-meta {
    flex: 0 1 170px;
    max-width: 40%;
    gap: 1px;
  }
  .row-placeholder {
    padding: 20px 14px;
    color: var(--muted);
    border-bottom: 1px solid var(--border);
  }
  .list-footer {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 9px 14px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--muted);
    flex-shrink: 0;
  }
</style>
