<script lang="ts">
  import { fly } from "svelte/transition";
  import { toasts, dismissToast } from "./toasts";
</script>

<div class="toast-stack" aria-live="polite" aria-atomic="false">
  {#each $toasts as toast (toast.id)}
    <div
      class="toast"
      data-tone={toast.tone}
      role="status"
      transition:fly={{ y: 12, duration: 160 }}
    >
      <span>{toast.text}</span>
      <button aria-label="关闭提示" onclick={() => dismissToast(toast.id)}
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
    display: grid;
    gap: 8px;
    width: min(540px, calc(100vw - 32px));
    pointer-events: none;
  }
  .toast {
    --tone: var(--accent);
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 10px 12px 10px 18px;
    border: 1px solid var(--tone);
    border-left-width: 4px;
    border-radius: 12px;
    background: var(--surface);
    color: var(--text);
    box-shadow: 0 8px 32px #0002;
  }
  .toast[data-tone="info"] {
    --tone: #5085bc;
  }
  .toast[data-tone="warning"] {
    --tone: #a66c1c;
  }
  .toast[data-tone="error"] {
    --tone: #c04f4f;
  }
  .toast span {
    flex: 1;
    overflow-wrap: anywhere;
  }
  .toast button {
    min-width: 36px;
    min-height: 36px;
    padding: 2px;
  }
  @media (prefers-reduced-motion: reduce) {
    .toast {
      transform: none !important;
    }
  }
</style>
