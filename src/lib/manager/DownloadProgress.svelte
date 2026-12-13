<script lang="ts">
  import { format as localeFormat, tr } from "../i18n";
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
    <span>{tr("common.currentMod")} <strong>{localeFormat().percent.format(percent / 100)}</strong></span>{#if count > 1}<span
        >{tr("common.modsDownloaded")} <strong>{completed}/{count}</strong></span
      >{/if}
  </div>
  <progress
    aria-label={tr("common.currentModProgress")}
    max="100"
    value={percent}
    aria-valuetext={tr("common.modsDownloadedLabel", { percent: localeFormat().percent.format(percent / 100), done: completed, total: count })}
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
