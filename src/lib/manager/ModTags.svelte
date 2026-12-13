<script lang="ts">
  import { tr } from "../i18n";
  import { onMount, tick } from "svelte";
  import { finishPageMotion } from "../components/motion";
  let { items }: { items: { text: string; kind: string }[] } = $props();
  let region: HTMLSpanElement, ruler: HTMLSpanElement, popup: HTMLSpanElement;
  let visible = $state(0),
    opened = $state(false);
  const id = $props.id();
  function measure() {
    if (!region || !ruler) return;
    const widths = [...ruler.querySelectorAll<HTMLElement>("[data-tag]")].map(
      (node) => node.offsetWidth,
    );
    const available = region.clientWidth,
      gap = 4;
    if (
      widths.reduce((sum, width) => sum + width, 0) +
        Math.max(0, widths.length - 1) * gap <=
      available
    ) {
      visible = widths.length;
      return;
    }
    const counter =
      ruler.querySelector<HTMLElement>("[data-counter]")?.offsetWidth || 32;
    let count = 0,
      used = 0;
    for (const width of widths) {
      if (used + width + gap + counter > available) break;
      used += width + gap;
      count++;
    }
    visible = count;
  }
  $effect(() => {
    items;
    void tick().then(measure);
  });
  onMount(() => {
    const observer = new ResizeObserver(measure);
    observer.observe(region);
    observer.observe(ruler);
    return () => observer.disconnect();
  });
  function toggle(event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    if (popup.matches(":popover-open")) {
      popup.hidePopover();
      return;
    }
    finishPageMotion();
    popup.showPopover();
    const height = popup.offsetHeight;
    const below = innerHeight - rect.bottom - 18;
    const above = rect.top - 18;
    const upwards = height > below && above > below;
    const top = upwards ? rect.top - height - 6 : rect.bottom + 6;
    popup.dataset.motionSide = upwards ? "above" : "below";
    popup.style.left = `${Math.max(12, Math.min(rect.left, innerWidth - popup.offsetWidth - 12))}px`;
    popup.style.top = `${Math.max(12, Math.min(top, innerHeight - height - 12))}px`;
  }
</script>

<span class="tag-strip" bind:this={region}>
  {#each items.slice(0, visible) as item}<span
      class={`mod-tag tag-${item.kind}`}>{item.text}</span
    >{/each}
  {#if visible < items.length}<button
      type="button"
      class="mod-tag tag-more"
      aria-controls={id}
      aria-expanded={opened}
      aria-label={tr("common.moreTagsShowAllTags", { count: items.length - visible })}
      onclick={toggle}>+{items.length - visible}</button
    >{/if}
  <span class="tag-ruler" aria-hidden="true" bind:this={ruler}
    >{#each items as item}<span data-tag class={`mod-tag tag-${item.kind}`}
        >{item.text}</span
      >{/each}<span data-counter class="mod-tag tag-more">+{items.length}</span
    ></span
  >
</span>
<span
  {id}
  class="tag-popup motion-popover"
  inert={!opened}
  popover="auto"
  bind:this={popup}
  onbeforetoggle={(event) => (opened = (event as ToggleEvent).newState === "open")}
>
  <span class="tag-popup-title">{tr("common.allTags")}</span>
  {#each items as item}<span class={`mod-tag tag-${item.kind}`}
      >{item.text}</span
    >{/each}
</span>
