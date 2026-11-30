<script lang="ts">
  let {
    downloaded,
    total,
    completed,
    count,
  }: { downloaded: number; total: number; completed: number; count: number } =
    $props();
  const percent = $derived(
    total > 0
      ? Math.min(100, Math.max(0, Math.floor((downloaded / total) * 100)))
      : 0,
  );
</script>

<div class="download-progress">
  <div class="progress-labels">
    <span>当前模组 <strong>{percent}%</strong></span>{#if count > 1}<span
        >已下载模组 <strong>{completed}/{count}</strong></span
      >{/if}
  </div>
  <progress
    aria-label="当前模组下载进度"
    max="100"
    value={percent}
    aria-valuetext={`${percent}%，已下载 ${completed}/${count} 个模组`}
  ></progress>
</div>

<style>
  .progress-labels {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .progress-labels strong {
    color: var(--text);
  }
  progress {
    width: 100%;
    accent-color: var(--accent);
  }
</style>
