<script lang="ts">
  import { loadIcon, iconRevision } from "./icons";
  let { hash }: { hash: string } = $props();
  let element: HTMLSpanElement;
  let url = $state<string | null>(null);
  $effect(() => {
    void $iconRevision;
    const current = hash;
    let active = true;
    url = null;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          observer.disconnect();
          void loadIcon(current).then((value) => {
            if (active) url = value;
          });
        }
      },
      { rootMargin: "100px" },
    );
    observer.observe(element);
    return () => {
      active = false;
      observer.disconnect();
    };
  });
</script>

<span class="mod-icon" bind:this={element} aria-hidden="true">
  {#if url}<img
      src={url}
      alt=""
      width="40"
      height="40"
      decoding="async"
      onerror={() => (url = null)}
    />
  {:else}
    <svg class="default-mod-icon" viewBox="0 0 40 40" fill="none">
      <path
        d="m20 7 12 7v13l-12 7-12-7V14Z"
        fill="currentColor"
        opacity=".16"
      />
      <path
        d="m20 7 12 7-12 7-12-7 12-7Zm-12 7v13l12 7 12-7V14M20 21v13"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linejoin="round"
      />
      <path
        d="m14 10.5 12 7v5"
        stroke="currentColor"
        stroke-width="2.5"
        stroke-linecap="round"
      />
    </svg>
  {/if}
</span>
