<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import Modal from "../components/Modal.svelte";
  import TitleBar from "./TitleBar.svelte";
  import { manager } from "./api";
  import { formatError } from "./errors";
  import type { ManagedInstance, AppendRecord } from "../generated/Library";
  let {
    instance,
    onclose,
  }: { instance: ManagedInstance; onclose: () => void } = $props();
  let open = $state(true),
    loading = $state(true),
    error = $state("");
  let record = $state<AppendRecord | null>(null),
    disposed = false;
  $effect(() => {
    if (!open) onclose();
  });
  onMount(() => {
    void manager
      .recentRecord(instance.id)
      .then((r) => {
        if (!disposed) record = r;
      })
      .catch((e) => {
        if (!disposed) error = formatError(e);
      })
      .finally(() => {
        if (!disposed) loading = false;
      });
  });
  onDestroy(() => {
    disposed = true;
  });
</script>

<Modal
  windowTitlebar={recordBar}
  bind:open
  title={`${instance?.name || "实例"} · 操作记录`}
>
  {#if error}<p class="banner error" role="alert">{error}</p>{/if}
  {#if loading}<p class="muted">正在读取记录…</p>{/if}
  <p class="muted">仅保留此实例最近一次成功操作的变化记录。</p>
  {#if instance}<p class="mono record-instance-path">
      {instance.directory}
    </p>{/if}
  {#if instance && record}
    {#if record.migration}
      <p>
        {new Date(record.completedAt * 1000).toLocaleString()} · 设置与数据迁移 ·
        {record.migration.mode === "move" ? "移动文件" : "复制文件"}
      </p>
      <p class="mono record-instance-path">来源：{record.migration.source}</p>
      <p class="mono record-instance-path">目标：{record.migration.target}</p>
      <p>迁移内容：{record.migration.items.join("、")}</p>
      {#if record.migration.replaced.length}<details>
          <summary>替换 {record.migration.replaced.length} 项</summary
          >{#each record.migration.replaced as path}<p
              class="mono record-instance-path"
            >
              {path}
            </p>{/each}
        </details>{/if}
      {#each record.migration.skipped as note}<p class="muted">{note}</p>{/each}
    {:else}
      <details open>
        <summary
          >{new Date(record.completedAt * 1000).toLocaleString()} · {record
            .changes.length} 项文件变化</summary
        >
        {#each record.changes as change}<p class="mono">
            {change.before === null
              ? "新增"
              : change.after === null
                ? "移除"
                : "替换"} · {change.path}
          </p>{/each}
      </details>
    {/if}
  {:else if !loading && !error}<p class="empty">此实例暂无成功操作记录</p>{/if}
</Modal>
{#snippet recordBar()}<TitleBar section="操作记录" />{/snippet}
