<script lang="ts" generics="T extends DropdownValue">
  import { tr } from "../i18n";
  import { tick } from "svelte";
  import { finishPageMotion } from "./motion";
  import type {
    DropdownGroup,
    DropdownOption,
    DropdownValue,
  } from "./dropdown";

  let {
    value = $bindable(),
    options,
    label,
    placeholder,
    searchable = false,
    searchPlaceholder,
    empty,
    status = "",
    disabled = false,
    inline = false,
    hideLabel = false,
    groups = [],
    testId,
    onopen,
    onchange,
    onaction,
  }: {
    value: T;
    options: readonly DropdownOption<T>[];
    label: string;
    placeholder?: string;
    searchable?: boolean;
    searchPlaceholder?: string;
    empty?: string;
    status?: string;
    disabled?: boolean;
    inline?: boolean;
    hideLabel?: boolean;
    groups?: readonly DropdownGroup[];
    testId?: string;
    onopen?: () => void;
    onchange?: (value: T) => void;
    onaction?: (value: T) => void;
  } = $props();

  const id = $props.id();
  let trigger: HTMLButtonElement, popup: HTMLDivElement, list: HTMLDivElement;
  let search = $state<HTMLInputElement>();
  let opened = $state(false),
    query = $state(""),
    active = $state<T | undefined>(undefined);
  const selected = $derived(options.find((option) => option.value === value));
  const filtered = $derived.by(() => {
    const filter = query.trim().toLocaleLowerCase();
    return options.filter(
      (option) =>
        !filter ||
        option.value === "" ||
        option.value === null ||
        `${option.label} ${option.description || ""}`
          .toLocaleLowerCase()
          .includes(filter),
    );
  });
  const positions = $derived(
    new Map(filtered.map((option, index) => [option.value, index])),
  );
  const navigable = $derived(filtered.filter((option) => !option.disabled));
  const activeId = $derived(
    active !== undefined && positions.has(active)
      ? optionId(active)
      : undefined,
  );

  $effect(() => {
    if (!opened) return;
    filtered;
    void tick().then(() => {
      if (opened) position();
    });
  });
  $effect(() => {
    if (!opened) return;
    const scroll = (event: Event) => {
      if (event.target instanceof Node && !popup.contains(event.target))
        close(false);
    };
    window.addEventListener("scroll", scroll, true);
    window.addEventListener("resize", position);
    return () => {
      window.removeEventListener("scroll", scroll, true);
      window.removeEventListener("resize", position);
    };
  });
  $effect(() => {
    if (disabled && opened) close(false);
  });

  function optionId(value: T) {
    return `${id}-option-${positions.get(value)}`;
  }
  function position() {
    if (!popup.matches(":popover-open")) return;
    const rect = trigger.getBoundingClientRect();
    const below = innerHeight - rect.bottom - 16,
      above = rect.top - 16;
    const upwards = below < (searchable ? 260 : 180) && above > below;
    popup.dataset.motionSide = upwards ? "above" : "below";
    const room = upwards ? above : below;
    const width = Math.min(
      Math.max(rect.width, searchable ? (groups.length ? 300 : 240) : onaction ? 192 : 154),
      innerWidth - 20,
    );
    popup.style.width = `${width}px`;
    popup.style.maxHeight = `${Math.max(0, Math.min(360, room))}px`;
    popup.style.left = `${Math.max(10, Math.min(rect.left, innerWidth - width - 10))}px`;
    popup.style.top = `${upwards ? rect.top - popup.offsetHeight - 6 : rect.bottom + 6}px`;
  }
  async function open(last = false) {
    if (popup.matches(":popover-open")) {
      close();
      return;
    }
    if (disabled) return;
    finishPageMotion();
    query = "";
    active = navigable.find((option) => option.value === value)?.value;
    if (active === undefined) active = navigable.at(last ? -1 : 0)?.value;
    popup.showPopover();
    onopen?.();
    await tick();
    if (!opened) return;
    position();
    (searchable ? search : list)?.focus({ preventScroll: true });
    scrollActive();
  }
  function close(focus = true) {
    popup.hidePopover();
    if (focus) trigger.focus({ preventScroll: true });
  }
  function choose(option: DropdownOption<T>) {
    if (option.disabled) return;
    if (onaction) {
      close();
      onaction(option.value);
      return;
    }
    const changed = option.value !== value;
    value = option.value;
    close();
    if (changed) onchange?.(value);
  }
  function scrollActive() {
    if (activeId)
      document.getElementById(activeId)?.scrollIntoView({ block: "nearest" });
  }
  function searchChanged(event: Event & { currentTarget: HTMLInputElement }) {
    query = event.currentTarget.value;
    const nonempty = navigable.find(
      (option) => option.value !== "" && option.value !== null,
    );
    active = (query.trim() && nonempty ? nonempty : navigable[0])?.value;
  }
  async function keydown(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "Tab") {
      close();
    } else if (
      ["ArrowDown", "ArrowUp"].includes(event.key) ||
      (!searchable && ["Home", "End"].includes(event.key))
    ) {
      event.preventDefault();
      const index = navigable.findIndex((option) => option.value === active);
      const next =
        event.key === "Home"
          ? 0
          : event.key === "End"
            ? navigable.length - 1
            : index + (event.key === "ArrowDown" ? 1 : -1);
      active =
        navigable[Math.min(navigable.length - 1, Math.max(0, next))]?.value;
      await tick();
      scrollActive();
    } else if (event.key === "Enter" || (!searchable && event.key === " ")) {
      event.preventDefault();
      const option =
        navigable.find((option) => option.value === active) ?? navigable[0];
      if (option) choose(option);
    }
  }
</script>

<div class="dropdown" class:inline>
  {#if !hideLabel}<label id={`${id}-label`} for={id}>{label}</label>{/if}
  <button
    bind:this={trigger}
    {id}
    type="button"
    class="dropdown-trigger"
    {disabled}
    data-testid={testId}
    aria-label={onaction ? label : tr("common.optionLabel", { label, value: selected?.label || placeholder || tr("common.select") })}
    aria-haspopup={onaction ? "menu" : searchable ? "dialog" : "listbox"}
    aria-expanded={opened}
    aria-controls={`${id}-${searchable ? "popup" : "list"}`}
    popovertarget={`${id}-popup`}
    onclick={(event) => {
      event.preventDefault();
      void open();
    }}
    onkeydown={(event) => {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        void open(event.key === "ArrowUp");
      }
    }}
  >
    <span>{selected?.label || placeholder || tr("common.select")}</span>
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4 6 4 4 4-4" /></svg>
  </button>
  <div
    bind:this={popup}
    id={`${id}-popup`}
    class="dropdown-popup motion-popover"
    inert={!opened}
    popover="auto"
    role={searchable ? "dialog" : "presentation"}
    aria-label={searchable ? tr("common.choose", { name: label }) : undefined}
    onbeforetoggle={(event) => (opened = (event as ToggleEvent).newState === "open")}
  >
    {#if searchable}
      <div class="dropdown-search">
        <input
          bind:this={search}
          value={query}
          type="search"
          role="combobox"
          aria-label={tr("common.searchLabel", { category: label })}
          placeholder={searchPlaceholder ?? tr("common.searchOptions")}
          aria-expanded={opened}
          aria-autocomplete="list"
          aria-controls={`${id}-list`}
          aria-activedescendant={activeId}
          oninput={searchChanged}
          onkeydown={keydown}
        />
        {#if status}<small role="status">{status}</small>{/if}
      </div>
    {/if}
    <div
      bind:this={list}
      id={`${id}-list`}
      class="dropdown-options"
      role={onaction ? "menu" : "listbox"}
      aria-label={label}
      aria-activedescendant={searchable ? undefined : activeId}
      tabindex="-1"
      onkeydown={keydown}
    >
      {#if groups.length}
        {#each groups as group (group.id)}
          {@const entries = filtered.filter(
            (option) => option.group === group.id,
          )}
          {#if entries.length || (!query.trim() && group.id !== "unknown")}
            <div
              class="dropdown-group"
              data-channel={group.id}
              role="group"
              aria-label={group.label}
            >
              <div class="dropdown-group-heading">
                <strong>{group.label}</strong><span>{entries.length}</span>
              </div>
              {#each entries as option (option.value)}{@render optionRow(
                  option,
                )}
              {:else}<p class="dropdown-empty">{tr("common.noVersions")}</p>{/each}
            </div>
          {/if}
        {/each}
      {:else}
        {#each filtered as option (option.value)}{@render optionRow(
            option,
          )}{/each}
      {/if}
      {#if !filtered.some((option) => option.value !== "" && option.value !== null) && (query.trim() || !groups.length)}
        <p class="dropdown-empty" role="status">{empty ?? tr("common.noMatchingOptions")}</p>
      {/if}
    </div>
  </div>
</div>

{#snippet optionRow(option: DropdownOption<T>)}
  <button
    type="button"
    id={optionId(option.value)}
    role={onaction ? "menuitem" : "option"}
    tabindex="-1"
    aria-selected={onaction ? undefined : option.value === value}
    class:danger={option.danger}
    class:active={option.value === active}
    disabled={option.disabled}
    onmousedown={(event) => event.preventDefault()}
    onclick={() => choose(option)}
  >
    <span
      >{option.label}{#if option.description}<small>{option.description}</small
        >{/if}</span
    >
    {#if option.value === value}<span class="dropdown-mark" aria-hidden="true"
        >✓</span
      >{/if}
  </button>
{/snippet}

<style>
  .dropdown {
    display: grid;
    align-content: start;
    gap: 5px;
    min-width: 0;
  }
  .dropdown.inline {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .dropdown.inline > label {
    flex-shrink: 0;
  }
  .dropdown-trigger {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-width: 0;
    min-height: 34px;
    text-align: left;
  }
  .dropdown-trigger span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dropdown-trigger svg {
    width: 16px;
    height: 16px;
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    transition: rotate var(--motion-menu) var(--motion-ease-out);
  }
  .dropdown-trigger[aria-expanded="true"] {
    border-color: var(--accent);
  }
  .dropdown-trigger[aria-expanded="true"] svg {
    rotate: 180deg;
  }
  .dropdown-popup {
    position: fixed;
    inset: auto;
    margin: 0;
    padding: 0;
    overflow: hidden;
    color: var(--ink, var(--text));
    background: var(--surface);
    border: 1px solid var(--line, var(--border));
    border-radius: var(--radius-panel, 8px);
    box-shadow: var(--shadow, 0 8px 28px #0003);
    flex-direction: column;
  }
  .dropdown-popup:popover-open {
    display: flex;
  }
  .dropdown-search {
    padding: 8px;
    flex-shrink: 0;
    display: grid;
    gap: 5px;
    border-bottom: 1px solid var(--line, var(--border));
  }
  .dropdown-search input {
    width: 100%;
  }
  .dropdown-options {
    min-height: 0;
    overflow: auto;
    scrollbar-width: thin;
    padding: 5px;
    overscroll-behavior: contain;
    outline: none;
  }
  .dropdown-options button {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 34px;
    padding: 7px 10px;
    text-align: left;
    background: transparent;
    border: 1px solid transparent;
  }
  .dropdown-options button > span:first-child {
    min-width: 0;
    flex: 1;
    overflow-wrap: anywhere;
  }
  .dropdown-options button small {
    display: block;
    color: var(--muted);
    font-size: 11px;
  }
  .dropdown-options button.active,
  .dropdown-options button:hover:not(:disabled) {
    background: var(--accent-subtle, var(--soft));
    border-color: var(--line, var(--border));
  }
  .dropdown-options button[aria-selected="true"] {
    color: var(--accent);
    font-weight: 600;
  }
  .dropdown-options button.danger {
    color: var(--danger);
    border-top-color: var(--line);
  }
  .dropdown-options button.danger:hover:not(:disabled),
  .dropdown-options button.danger.active {
    background: var(--danger-bg);
  }
  .dropdown-mark {
    flex: none;
  }
  .dropdown-group {
    --channel: #82918a;
  }
  .dropdown-group[data-channel="release"] {
    --channel: #35a667;
  }
  .dropdown-group[data-channel="beta"] {
    --channel: #e1b625;
  }
  .dropdown-group[data-channel="alpha"] {
    --channel: #d75151;
  }
  .dropdown-group + .dropdown-group {
    margin-top: 5px;
    border-top: 1px solid var(--line, var(--border));
  }
  .dropdown-group-heading {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 7px 10px;
    color: var(--muted);
  }
  .dropdown-group button {
    border-inline-end: 3px solid var(--channel);
  }
  .dropdown-empty {
    padding: 9px 10px;
    color: var(--muted);
    font-size: 12px;
  }
  @media (forced-colors: active) {
    .dropdown-options button.active {
      outline: 1px solid Highlight;
      outline-offset: -2px;
    }
  }
</style>
