<script lang="ts">
  import { tr } from "../i18n";
  import { tooltip } from "../components/tooltip";
  import { onMount } from "svelte";
  import { isTauri } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import appIcon from "../../../src-tauri/icons/icon.png";

  let { section }: { section?: string } = $props();
  let maximized = $state(false),
    focused = $state(true),
    failure = $state("");
  const desktop = isTauri();

  async function control(action: "minimize" | "maximize" | "close") {
    if (!desktop) return;
    failure = "";
    try {
      const window = getCurrentWindow();
      if (action === "minimize") await window.minimize();
      else if (action === "close") await window.close();
      else {
        await window.toggleMaximize();
        maximized = await window.isMaximized();
      }
    } catch {
      failure = tr("window.windowActionFailedTryAgain");
    }
  }

  onMount(() => {
    if (!desktop) return;
    const window = getCurrentWindow();
    let disposed = false;
    const listeners: UnlistenFn[] = [];
    const keep = (unlisten: UnlistenFn) =>
      disposed ? unlisten() : listeners.push(unlisten);
    const refresh = async () => {
      try {
        maximized = await window.isMaximized();
      } catch {
        /* 下次窗口事件重试。 */
      }
    };
    void refresh();
    void window
      .onResized(() => void refresh())
      .then(keep)
      .catch(() => {});
    void window
      .onFocusChanged(({ payload }) => {
        focused = payload;
      })
      .then(keep)
      .catch(() => {});
    return () => {
      disposed = true;
      listeners.forEach((unlisten) => unlisten());
    };
  });
</script>

<header class="titlebar" class:unfocused={!focused} aria-label={tr("window.windowTitleBar")}>
  <div class="titlebar-brand" data-tauri-drag-region>
    <img src={appIcon} width="22" height="22" alt="" />
    <strong>MMCM</strong>
  </div>
  <div class="titlebar-drag" data-tauri-drag-region>
    {#if section}<span>{section}</span>{/if}
    {#if failure}<span class="window-error" role="status">{failure}</span>{/if}
  </div>
  <div class="window-controls">
    <button
      aria-label={tr("window.minimize")}
      use:tooltip={tr("window.minimize")}
      disabled={!desktop}
      onclick={() => control("minimize")}
      ><svg aria-hidden="true" viewBox="0 0 16 16"><path d="M3 8.5h10" /></svg
      ></button
    >
    <button
      aria-label={maximized ? tr("window.restoreWindow") : tr("window.maximize")}
      use:tooltip={maximized ? tr("window.restoreWindow") : tr("window.maximize")}
      disabled={!desktop}
      onclick={() => control("maximize")}
      ><svg aria-hidden="true" viewBox="0 0 16 16"
        >{#if maximized}<path d="M5.5 5.5v-3h8v8h-3m-8-5h8v8h-8Z" />{:else}<path
            d="M3.5 3.5h9v9h-9Z"
          />{/if}</svg
      ></button
    >
    <button
      class="window-close"
      aria-label={tr("window.closeWindow")}
      use:tooltip={tr("window.closeWindow")}
      disabled={!desktop}
      onclick={() => control("close")}
      ><svg aria-hidden="true" viewBox="0 0 16 16"
        ><path d="m3.5 3.5 9 9m0-9-9 9" /></svg
      ></button
    >
  </div>
</header>
