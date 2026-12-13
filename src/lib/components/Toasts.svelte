<script lang="ts">
  import { tr } from "../i18n";
  import { rearrange, reveal } from "./motion";
  import { toasts, dismissToast } from "./toasts";

  // 模态窗口会隔离外部交互，短提示随当前窗口挂载。
  function attach(stack: HTMLElement) {
    const parent = stack.parentElement!;
    function sync(event?: Event) {
      if (event && !(event.target instanceof HTMLDialogElement)) return;
      const host = document.querySelector("dialog:modal:focus-within") ||
        document.querySelector("dialog:modal") || parent;
      if (stack.parentElement !== host) host.append(stack);
    }
    sync();
    document.addEventListener("toggle", sync, true);
    return {
      destroy() {
        document.removeEventListener("toggle", sync, true);
        stack.remove();
      },
    };
  }
</script>

<div use:attach class="toast-stack" aria-live="polite" aria-atomic="false">
  {#each $toasts as toast (toast.id)}
    <div
      class="toast"
      data-tone={toast.tone}
      role="status"
      transition:reveal={{ y: 16 }}
      animate:rearrange
    >
      <span>{typeof toast.text === "function" ? toast.text() : toast.text}</span>
      <button aria-label={tr("common.dismissNotification")} onclick={() => dismissToast(toast.id)}
        >×</button
      >
    </div>
  {/each}
</div>

<style>
  .toast-stack {
    position: fixed;
    bottom: 24px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 10000;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    width: min(520px, calc(100vw - 32px));
    pointer-events: none;
  }
  .toast {
    --tone: var(--action-positive);
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: 16px;
    max-width: 100%;
    padding: 7px 8px 7px 15px;
    border: 1px solid var(--line);
    border-left: 4px solid var(--tone);
    border-radius: var(--radius-panel);
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }
  .toast[data-tone="info"] {
    --tone: var(--accent);
  }
  .toast[data-tone="warning"] {
    --tone: var(--warn);
  }
  .toast[data-tone="error"] {
    --tone: var(--danger);
  }
  .toast span {
    flex: 1;
    overflow-wrap: anywhere;
    white-space: pre-line;
    max-height: 20vh;
    overflow: auto;
    scrollbar-width: thin;
  }
  .toast button {
    border: 0;
    color: var(--muted);
    font-size: 18px;
    width: 28px;
    height: 28px;
    padding: 2px;
  }
</style>
