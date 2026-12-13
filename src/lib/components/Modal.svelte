<script lang="ts">
  import { tr } from "../i18n";
  import { onDestroy, type Snippet } from "svelte";
  import { finishPageMotion } from "./motion";
  let {
    open = $bindable(false),
    title,
    busy = false,
    dismissible = true,
    children,
    windowTitlebar,
  }: {
    open?: boolean;
    title: string;
    busy?: boolean;
    dismissible?: boolean;
    children: Snippet;
    windowTitlebar?: Snippet;
  } = $props();
  let dialog: HTMLDialogElement;
  const id = $props.id();
  $effect(() => {
    if (open && !dialog.open) {
      finishPageMotion();
      dialog.showModal();
    } else if (!open && dialog.open) dialog.close();
  });
  onDestroy(() => {
    if (dialog?.open) dialog.close();
  });
</script>

<dialog
  bind:this={dialog}
  class="desktop-dialog motion-dialog"
  class:with-window-bar={!!windowTitlebar}
  inert={!open}
  aria-labelledby={id}
  oncancel={(event) => {
    if (busy || !dismissible) event.preventDefault();
    else open = false;
  }}
  onclose={() => {
    if (!dialog.open) open = false;
  }}
>
  <div class="dialog-surface">
    <header class="dialog-heading">
      <h2 {id}>{title}</h2>
      {#if dismissible}
        <button
          disabled={busy}
          onclick={() => {
            open = false;
          }}
          aria-label={tr("common.closeLabel", { name: title })}>{tr("common.close")}</button
        >
      {/if}
    </header>
    <div class="dialog-body">{@render children()}</div>
  </div>
  {#if open && windowTitlebar}
    <div class="modal-window-bar">{@render windowTitlebar()}</div>
  {/if}
</dialog>

<style>
  .desktop-dialog {
    overflow: visible;
  }
  .dialog-surface {
    display: flex;
    flex-direction: column;
    max-height: inherit;
    overflow: hidden;
  }
  .dialog-heading {
    flex-shrink: 0;
  }
  .dialog-body {
    min-height: 0;
  }
</style>
