<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { tr, format } from "../i18n";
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
  title={tr("common.history", { name: instance?.name || tr("common.instance") })}
>
  {#if error}<p class="banner error" role="alert">{error}</p>{/if}
  {#if loading}<p class="muted">{tr("common.loadingHistory")}</p>{/if}
  <p class="muted">{tr("common.onlyTheLastSuccessfulOperationFor")}</p>
  {#if instance}<p class="mono record-instance-path">
      {instance.directory}
    </p>{/if}
  {#if instance && record}
    {#if record.migration}
      <p>
        {tr("common.settingsAndDataTransfer", { date: format().date.format(record.completedAt * 1000), mode: record.migration.mode === "move" ? tr("common.moveFiles") : tr("common.copyFiles") })}
      </p>
      <p class="mono record-instance-path">{tr("common.source", { name: record.migration.source })}</p>
      <p class="mono record-instance-path">{tr("common.target", { path: record.migration.target })}</p>
      <p>{tr("common.transferred", { items: format().list.format(record.migration.items.map(item => record?.messages?.[item] ? uiText(item,record.messages[item]) : item)) })}</p>
      {#if record.migration.replaced.length}<details>
          <summary>{tr("common.replacedItems", { count: record.migration.replaced.length })}</summary
          >{#each record.migration.replaced as path}<p
              class="mono record-instance-path"
            >
              {path}
            </p>{/each}
        </details>{/if}
      {#each record.migration.skipped as note}<p class="muted">{uiText(note,record.messages?.[note])}</p>{/each}
    {:else}
      <details open>
        <summary
          >{tr("common.fileChanges", { date: format().date.format(record.completedAt * 1000), count: record
            .changes.length })}</summary
        >
        {#each record.changes as change}<p class="mono">
            {change.before === null
              ? tr("common.added")
              : change.after === null
                ? tr("common.removed")
                : tr("common.replaced")} · {change.path}
          </p>{/each}
      </details>
    {/if}
  {:else if !loading && !error}<p class="empty">{tr("common.noSuccessfulOperationsRecordedForThis")}</p>{/if}
</Modal>
{#snippet recordBar()}<TitleBar />{/snippet}
