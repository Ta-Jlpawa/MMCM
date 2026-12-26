<script lang="ts">
  import { format as localeFormat, tr } from "../i18n";
  import { message as uiText } from "../i18n/messages";
  import type { PackFormat } from "../generated/Modpack";
  import type { ModpackSession } from "./modpackSession.svelte";

  let {
    session, title, version, format, minecraft, loader, loaderVersion, modMode,
    destination, bytes, deciding, cancelling, oncancel, onfinish, onerror,
  }: {
    session: ModpackSession;
    title: string;
    version: string;
    format: PackFormat;
    minecraft: string;
    loader: string;
    loaderVersion: string;
    modMode: string;
    destination: string;
    bytes: (n: number) => string;
    deciding: boolean;
    cancelling: boolean;
    oncancel: () => void;
    onfinish: () => void;
    onerror: () => void;
  } = $props();

  const view = $derived(session.view);
  const review = $derived(view?.question?.kind === "export" ? view.question : null);
  const completed = $derived(view?.state === "completed");
  const failed = $derived(view?.state === "failed");
  const cancelled = $derived(view?.state === "cancelled");
  const working = $derived(session.running && !view?.question && !completed && !failed && !cancelled);
  const heading = $derived(
    review ? tr("modpacks.reviewTitle")
      : completed ? tr("modpacks.modpackExported")
      : failed ? tr("modpacks.modpackExportFailed")
      : cancelled ? tr("modpacks.exportCancelled")
      : view ? uiText(view.phase, view.ui) : tr("progress.preparingExport"),
  );
  const warnings = $derived(review?.warnings ?? view?.outcome?.warnings ?? []);
  // 原生路径可能带有 Windows 扩展前缀，只调整界面显示。
  const output = $derived((view?.outcome?.output ?? review?.output ?? destination)
    .replace(/^\\\\\?\\UNC\\/i, "\\\\")
    .replace(/^\\\\\?\\(?=[a-z]:\\)/i, ""));
  const split = $derived(Math.max(output.lastIndexOf("/"), output.lastIndexOf("\\")) + 1);
  const stats = $derived(session.exportSummary);
  const total = $derived(view?.totalFiles || view?.totalBytes || 0);
  const done = $derived(view?.totalFiles ? view.completedFiles : view?.doneBytes ?? 0);
</script>

<section class="export-status" aria-label={tr("modpacks.modpackProgress")}>
  <div class="export-scroll">
    <div class="report">
      <header class:completed class:failed class:cancelled>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          {#if completed}
            <path d="m5 12 4.5 4.5L19 7" />
          {:else if failed || cancelled}
            <path d="m6 6 12 12M6 18 18 6" />
          {:else}
            <path d="M3 4h18v4H3zM4 8v12h16V8M9 12h6"/>
          {/if}
        </svg>
        <h2 aria-live="polite">{heading}</h2>
        {#if working && total}
          <span>{localeFormat().percent.format(done / total)}</span>
        {/if}
      </header>
      {#if working}
        <div class="transfer">
          {#if total}
            <progress max={total} value={done} aria-label={heading}></progress>
          {:else}
            <progress aria-label={heading}></progress>
          {/if}
          <div class="step-detail">
            {#if view?.totalFiles}
              <small>{tr("modpacks.processedOfFiles", { done, total })}</small>
            {:else if view?.totalBytes}
              <small>{bytes(done)} / {bytes(total)}</small>
            {/if}
            {#if view?.currentFile}
              <small class="file" title={view.currentFile}>{view.currentFile}</small>
            {/if}
          </div>
        </div>
      {/if}
      <dl>
        <div class="name"><dt>{tr("modpacks.modpackName")}</dt><dd>{title}</dd></div>
        <div><dt>{tr("modpacks.packVersion")}</dt><dd>{version}</dd></div>
        <div><dt>{tr("common.mcVersion")}</dt><dd>{minecraft}</dd></div>
        <div><dt>{tr("common.loader")}</dt><dd>{loader} {loaderVersion}</dd></div>
        <div><dt>{tr("modpacks.exportFormat")}</dt><dd>{format === "modrinth" ? "Modrinth" : "CurseForge"}</dd></div>
        <div><dt>{tr("modpacks.modFiles")}</dt><dd>{modMode}</dd></div>
        {#if stats}
          <div><dt>{tr("modpacks.fileCount")}</dt><dd>{localeFormat().number.format(stats.files)}</dd></div>
          <div><dt>{tr("modpacks.contentsSize")}</dt><dd>{bytes(stats.bytes)}</dd></div>
        {/if}
        <div class="destination">
          <dt>{tr("modpacks.outputFile")}</dt>
          <dd><strong>{output.slice(split)}</strong><span>{output.slice(0, split)}</span></dd>
        </div>
      </dl>
      {#if review?.overwrite}
        <p class="banner warning" role="alert">{tr("modpacks.overwriteNotice")}</p>
      {/if}
      {#if warnings.length}
        <details>
          <summary>{tr("modpacks.warnings", { count: warnings.length })}</summary>
          <ul>{#each warnings as warning}<li>{uiText(warning)}</li>{/each}</ul>
        </details>
      {/if}
      {#each view?.outcome?.residuals ?? [] as path}
        <p class="banner warning">{tr("modpacks.retainedFiles", { path })}</p>
      {/each}
      {#if session.error && view?.question?.kind !== "files"}
        <p class="banner error" role="alert">{session.error}</p>
      {/if}
    </div>
  </div>
  <footer>
    {#if !session.running}
      {#if failed}<button onclick={onerror}>{tr("modpacks.viewError")}</button>{/if}
      <button class="primary" onclick={onfinish}>{tr("modpacks.finish")}</button>
    {:else}
      <button disabled={deciding || view?.state === "committing" || view?.state === "cancelling"} onclick={oncancel}>
        {cancelling ? tr("modpacks.cancelling") : tr("modpacks.cancelExport")}
      </button>
      {#if review}
        <button class="primary" disabled={deciding} onclick={() => session.respond({ kind: "export" })}>
          {review.overwrite ? tr("modpacks.replaceAndExport") : tr("modpacks.export")}
        </button>
      {/if}
    {/if}
  </footer>
</section>

<style>
  .export-status {
    min-height: 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    flex: 1;
    container-type: inline-size;
  }
  .export-scroll {
    min-height: 0;
    overflow: auto;
    padding: 2px 4px 12px 2px;
    flex: 1;
  }
  .report {
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    padding: 18px 22px;
    overflow-wrap: anywhere;
    font-variant-numeric: tabular-nums;
  }
  header, footer {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  header span { margin-left: auto; color: var(--accent); font-weight: 600; }
  svg {
    width: 34px;
    height: 34px;
    padding: 6px;
    flex: none;
    border-radius: var(--radius-control);
    background: var(--accent-subtle);
    color: var(--accent);
    fill: none;
    stroke: currentColor;
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .completed svg { background: var(--action-positive-bg); color: var(--action-positive); }
  .failed svg { background: var(--danger-bg); color: var(--danger); }
  .cancelled svg { background: var(--soft); color: var(--muted); }
  .transfer { margin-top: 14px; display: grid; gap: 6px; color: var(--muted); }
  .step-detail { display: flex; align-items: baseline; gap: 14px; min-width: 0; }
  .step-detail:empty { display: none; }
  .step-detail small:first-child { flex-shrink: 0; }
  .step-detail .file { min-width: 0; max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  progress { width: 100%; height: 8px; accent-color: var(--accent); }
  dl {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1.3fr)) repeat(2, minmax(0, 1fr));
    gap: 18px 24px;
    border-top: 1px solid var(--line);
    margin: 16px 0 0;
    padding-top: 16px;
  }
  dt { margin: 0; }
  dt, .destination span { font-size: 12px; color: var(--muted); }
  dd { margin: 4px 0 0; }
  .name dd { font-weight: 600; }
  .destination {
    grid-column: 1/-1;
    border-top: 1px solid var(--line);
    padding-top: 14px;
    user-select: text;
  }
  .destination span { display: block; margin-top: 3px; }
  details { border-top: 1px solid var(--line); padding-top: 12px; margin-top: 14px; color: var(--warn); }
  summary { cursor: pointer; }
  ul { margin: 8px 0 0; padding-left: 20px; line-height: 1.65; }
  .banner { margin-top: 12px; }
  footer {
    border-top: 1px solid var(--line);
    padding: 10px 4px 2px;
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  @container (max-width: 800px) {
    dl { grid-template-columns: minmax(0, 1fr) minmax(0, .86fr) minmax(0, 1.14fr); }
  }
  @container (max-width: 660px) {
    .report { padding: 12px 14px; }
    dl { gap: 10px 14px; padding-top: 10px; margin-top: 10px; }
    dd { margin-top: 2px; font-size: 13px; }
    .destination { padding-top: 10px; }
  }
</style>
