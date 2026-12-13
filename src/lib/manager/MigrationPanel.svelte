<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { format as localeFormat, tr } from "../i18n";
  import Dropdown from "../components/Dropdown.svelte";
  const rootOptions: { value: MigrationRoot; label: string }[] = $derived([
    { value: "instance", label: tr("migration.instanceFolder") },
    { value: "gameRoot", label: tr("migration.gameRootFolder") },
  ]);
  import type { ChangeScope } from "../generated/Commands";
  import Modal from "../components/Modal.svelte";
  import InfoHint from "../components/InfoHint.svelte";
  import TitleBar from "./TitleBar.svelte";
  import type { LibraryCatalog, ManagedInstance } from "../generated/Library";
  import type { MigrationRoot } from "../generated/Migration";
  import { createMigrationController } from "./migrationController.svelte";
  import { untrack } from "svelte";
  let {
    source,
    catalog,
    onclose,
    onchanged,
    blocked = $bindable(false),
  }: {
    source: ManagedInstance;
    catalog: LibraryCatalog;
    onclose: () => void;
    onchanged: (scope?: ChangeScope) => Promise<void>;
    blocked?: boolean;
  } = $props();
  const session = createMigrationController(
    untrack(() => source),
    () => catalog,
    () => onclose(),
    (scope) => onchanged(scope),
  );
  $effect(() => {
    blocked = session.blocked;
  });
</script>

<Modal
  bind:open={session.open}
  title={tr("common.migrateSettingsAndData")}
  busy={session.working || session.running}
  windowTitlebar={windowBar}
>
  <div class="migration-body">
    {#if session.error}<p class="banner error" role="alert">
        {uiText(session.error)}
      </p>{/if}
    {#if session.confirming && session.preview}
      <h3>{tr("migration.theseTargetsAlreadyContainFiles")}</h3>
      <p>{tr("migration.continuingReplacesTheListedItemsCompletely")}</p>
      <div class="migration-conflicts">
        {#each session.preview.conflicts as path}<p class="mono">
            {path}
          </p>{/each}
      </div>
      <div class="migration-footer">
        <button
          onclick={() => {
            session.confirming = false;
          }}>{tr("common.cancelOperation")}</button
        ><button class="primary" onclick={() => session.execute(true)}
          >{tr("migration.replaceAndContinue")}</button
        >
      </div>
    {:else}
      <fieldset
        disabled={session.working || session.running}
        class="migration-fields"
      >
        <div class="migration-location">
          <strong>{tr("common.source", { name: source.name })}</strong>
          {#if session.rootFor(source.id)}<Dropdown
              label={tr("migration.sourceDataFolder")}
              bind:value={session.sourceRoot}
              options={rootOptions}
              onchange={() => void session.discover()}
            />{/if}
          <small class="mono"
            >{session.discovery?.directory || source.directory}</small
          >
        </div>
        <Dropdown
          label={tr("common.targetInstance")}
          bind:value={session.targetId}
          options={catalog.instances
            .filter((i) => i.id !== source.id)
            .map((i) => ({
              value: i.id,
              label:
                (session.nameCounts.get(i.name) || 0) > 1
                  ? `${i.name} (${i.directory})`
                  : i.name,
              description:
                (session.nameCounts.get(i.name) || 0) <= 1
                  ? i.directory
                  : undefined,
            }))}
          searchable
          placeholder={tr("common.chooseAnInstance")}
          searchPlaceholder={tr("common.searchByNameOrFolder")}
          onchange={() => {
            session.targetRoot = session.defaultRoot(session.targetId);
            session.changed();
          }}
        />
        {#if session.rootFor(session.targetId)}<Dropdown
            label={tr("migration.targetDataFolder")}
            bind:value={session.targetRoot}
            options={rootOptions}
            onchange={session.changed}
          />{/if}
        <small class="mono">{session.targetPath || tr("migration.noOtherRegisteredInstances")}</small>
        <div class="migration-mode">
          <label class="check"
            ><input
              type="radio"
              bind:group={session.mode}
              value="copy"
              onchange={() => {
                session.outcome = null;
              }}
            />{tr("common.copyFiles")}</label
          ><label class="check"
            ><input
              type="radio"
              bind:group={session.mode}
              value="move"
              onchange={() => {
                session.outcome = null;
              }}
            />{tr("common.moveFiles")}</label
          ><InfoHint
            label={tr("migration.transferMode")}
            text={tr("migration.closeBothGamesFirstFilesKeep")}
          />
        </div>
        <div class="migration-categories">
          {#each session.categories as category}
            {@const items =
              session.discovery?.items.filter(
                (i) => i.category === category.id,
              ) || []}
            {#if ["resources", "shaders", "saves"].includes(category.id)}
              {@const matches = items.filter((i) =>
                i.name
                  .toLowerCase()
                  .includes((session.query[category.id] || "").toLowerCase()),
              )}
              <details>
                <summary
                  >{category.name}<span
                    >{items.filter((i) => session.selectedIds.has(i.id))
                      .length}/{items.length}</span
                  ></summary
                >
                <input
                  aria-label={tr("common.searchLabel", { category: category.name })}
                  placeholder={tr("migration.searchByName")}
                  bind:value={session.query[category.id]}
                />
                <div class="migration-actions">
                  <button
                    type="button"
                    onclick={() => {
                      session.setSelection([
                        ...new Set([
                          ...session.selected,
                          ...matches.filter((i) => !i.error).map((i) => i.id),
                        ]),
                      ]);
                    }}>{tr("migration.selectFiltered")}</button
                  ><button
                    type="button"
                    onclick={() => {
                      const categoryIds = new Set(items.map((i) => i.id));
                      session.setSelection(
                        session.selected.filter((id) => !categoryIds.has(id)),
                      );
                    }}>{tr("selection.clear")}</button
                  >
                </div>
                <div class="migration-options">
                  {#each matches as item}<label class="check"
                      ><input
                        type="checkbox"
                        checked={session.selectedIds.has(item.id)}
                        disabled={!!item.error}
                        onchange={(e) =>
                          session.choose(item.id, e.currentTarget.checked)}
                      /><span
                        >{item.name}{#if item.error}<small>{uiText(item.error)}</small
                          >{/if}</span
                      ></label
                    >{:else}<p class="muted">{tr("migration.noItemsAvailable")}</p>{/each}
                </div>
              </details>
            {:else}
              <div class="migration-single">
                {#each items as item}<label class="check"
                    ><input
                      type="checkbox"
                      checked={session.selectedIds.has(item.id)}
                      disabled={!!item.error}
                      onchange={(e) =>
                        session.choose(item.id, e.currentTarget.checked)}
                    />{category.name}</label
                  >{:else}<span class="muted">{tr("migration.noFilesFound", { name: category.name })}</span
                  >{/each}
                {#if category.id === "dh"}<InfoHint
                    label={tr("migration.distantHorizonsData")}
                    text={tr("migration.transferChunkDataAndDatabaseLogs")}
                  />{:else if category.id === "xaero"}<InfoHint
                    label={tr("migration.xaeroData")}
                    text={tr("migration.transferMapsWaypointsNamesAndRelated")}
                  />{/if}
              </div>
            {/if}
          {/each}
        </div>
        <button type="button" onclick={session.discover}>{tr("migration.rescan")}</button>
      </fieldset>
      {#each session.discovery?.notices || [] as notice}<p class="muted">
          {uiText(notice)}
        </p>{/each}
      {#each session.outcome?.skipped || session.estimate.skipped as skipped}<p
          class="migration-notice"
        >
          {uiText(skipped)}
        </p>{/each}
      {#each session.outcome?.residuals || [] as residual}<p
          class="banner error mono"
        >
          {tr("migration.recoveryOrCleanupFiles", { path: residual })}
        </p>{/each}
      <div class="migration-footer">
        {#if session.working || session.running}<div
            class="migration-progress"
            role="status"
          >
            <span
              >{uiText(session.progress?.phase ?? "", session.progress?.ui) || tr("migration.checking")}{#if session.cancelling}
                {tr("migration.cancelling")}{/if}</span
            >{#if session.running && Number(session.progress?.totalBytes) > 0}<progress
                max="100"
                value={session.percent}
              ></progress><small
                >{tr("migration.items", { percent: localeFormat().percent.format(session.percent / 100), done: session.progress?.completed ||
                  0, total: session.progress?.total || 0 })}</small
              >{:else}<progress></progress>{/if}
          </div>
          <button disabled={session.cancelling} onclick={session.cancel}
            >{tr("migration.cancelTransfer")}</button
          >
        {:else}<span class="muted"
            >{tr("migration.itemsSelectedFiles", { count: session.selected.length, size: session.size(
              session.estimate.bytes,
            ), files: session.estimate.files })}</span
          ><button onclick={() => (session.open = false)}
            >{session.outcome?.success ? tr("common.close") : tr("common.cancel")}</button
          ><button
            class="primary"
            disabled={!session.discovery ||
              !session.targetId ||
              !session.selected.length ||
              session.outcome?.success}
            onclick={session.prepare}
            >{session.error ? tr("migration.recheckAndTransfer") : tr("migration.startTransfer")}</button
          >{/if}
      </div>
    {/if}
  </div>
</Modal>
{#snippet windowBar()}<TitleBar />{/snippet}

<style>
  .migration-body,
  .migration-fields {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }
  .migration-fields {
    border: 0;
    padding: 0;
    margin: 0;
  }
  .migration-location {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .mono {
    overflow-wrap: anywhere;
  }
  .migration-mode,
  .migration-single,
  .migration-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .migration-mode .check,
  .migration-single .check {
    margin: 0;
  }
  .migration-categories {
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
  }
  .migration-categories > details,
  .migration-single {
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
  }
  .migration-categories > :last-child {
    border-bottom: 0;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  summary span {
    float: right;
    color: var(--muted);
    font-weight: 400;
  }
  details > input {
    width: 100%;
    margin-top: 10px;
  }
  .migration-actions {
    margin: 8px 0;
  }
  .migration-actions button {
    padding: 5px 8px;
    font-size: 12px;
  }
  .migration-options {
    max-height: 180px;
    overflow: auto;
  }
  .migration-options .check {
    margin: 8px 0;
    overflow-wrap: anywhere;
  }
  .migration-options small {
    display: block;
    color: var(--danger);
  }
  .migration-footer {
    position: sticky;
    bottom: -20px;
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    background: var(--surface);
    border-top: 1px solid var(--line);
    padding: 12px 0;
    z-index: 1;
  }
  .migration-footer > span:first-child,
  .migration-progress {
    flex: 1;
    min-width: 130px;
  }
  .migration-progress {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .migration-progress progress {
    width: 100%;
  }
  .migration-conflicts {
    max-height: 240px;
    overflow: auto;
  }
  .migration-conflicts p {
    margin-bottom: 8px;
  }
  .migration-notice {
    color: var(--warn);
    font-size: 12px;
  }
</style>
