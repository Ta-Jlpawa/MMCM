<script lang="ts">
  import { onDestroy, type Snippet } from "svelte";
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
    if (open && !dialog.open) dialog.showModal();
    else if (!open && dialog.open) dialog.close();
  });
  onDestroy(() => {
    if (dialog?.open) dialog.close();
  });
</script>

<dialog
  bind:this={dialog}
  class="desktop-dialog"
  aria-labelledby={id}
  oncancel={(event) => {
    if (busy || !dismissible) event.preventDefault();
    else open = false;
  }}
  onclose={() => {
    if (!dialog.open) open = false;
  }}
>
  <header class="dialog-heading">
    <h2 {id}>{title}</h2>
    {#if dismissible}
      <button
        disabled={busy}
        onclick={() => {
          open = false;
        }}
        aria-label={`关闭${title}`}>关闭</button
      >
    {/if}
  </header>
  <div class="dialog-body">{@render children()}</div>
  {#if open && windowTitlebar}
    <div class="modal-window-bar">{@render windowTitlebar()}</div>
  {/if}
</dialog>
