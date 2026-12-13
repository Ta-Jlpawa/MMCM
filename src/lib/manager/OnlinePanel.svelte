<script lang="ts">
  import { message as uiText } from "../i18n/messages";
  import { tr } from "../i18n";
  import Dropdown from "../components/Dropdown.svelte";
  const platformOptions: { value: ModPlatform; label: string }[] = [
    { value: "modrinth", label: "Modrinth" },
    { value: "curseforge", label: "CurseForge" },
  ];
  import type { ChangeScope } from "../generated/Commands";
  import { formatError } from "./errors";
  import { tooltip } from "../components/tooltip";
  import { onMount, untrack } from "svelte";
  import Modal from "../components/Modal.svelte";
  import TitleBar from "./TitleBar.svelte";
  import ModVersionSelect from "./ModVersionSelect.svelte";
  import DownloadProgress from "./DownloadProgress.svelte";
  import { notify } from "../components/toasts";
  import { online, refreshOnlineInformation } from "./online";
  import type {
    OnlineAction,
    OnlineRequest,
    OnlineTask,
    ModPlatform,
  } from "../generated/Online";
  let {
    open = $bindable(false),
    showWindowTitle,
    request,
    onchanged,
  }: {
    open?: boolean;
    showWindowTitle: boolean;
    request: OnlineRequest | null;
    onchanged: (scope?: ChangeScope) => Promise<void>;
  } = $props();
  let session = $state<OnlineTask | null>(null);
  let error = $state("");
  let sending = $state(false);
  let stage = $state<"check" | "candidates">("check");
  let mode = $state("network");
  let queries = $state<Record<string, string>>({});
  let searchPlatforms = $state<Record<string, ModPlatform>>({});
  const platformName = (p?: ModPlatform | null) =>
    p === "curseforge" ? "CurseForge" : "Modrinth";
  let generation = 0;
  let currentId = "";
  let polling = false;
  const running = $derived(sending || !session || session.state === "running");
  const retryable = $derived(
    session?.state === "failed" &&
      !!session.error?.retryable &&
      !session.outcome?.residualDirectory,
  );
  const incompatible = $derived(
    session?.items.filter((i) => i.status !== "compatible") || [],
  );
  const enriched = $derived(request?.kind === "enrich");
  const title = $derived(
    enriched
      ? tr("online.fetchModInfo")
      : stage === "candidates"
        ? tr("online.findCompatibleModsLabel")
        : incompatible.length
          ? tr("online.incompatibleModsFound")
          : tr("online.applyMods"),
  );
  $effect(() => {
    const input = request;
    if (!open || !input) return;
    const token = ++generation;
    session = null;
    sending = false;
    error = "";
    stage = "check";
    mode = "network";
    untrack(
      () =>
        void online
          .start(input)
          .then(async (result) => {
            if (token !== generation) {
              await online.dismiss(result.id);
              return;
            }
            currentId = result.id;
            session = result;
          })
          .catch((e) => {
            if (token === generation) error = formatError(e);
          }),
    );
    return () => {
      generation++;
      const id = currentId;
      currentId = "";
      if (id)
        void online.dismiss(id).catch((e) => notify(formatError(e), "error"));
    };
  });
  async function accept(next: OnlineTask, token: number) {
    if (token !== generation || !open) return;
    if (session?.id === next.id && next.revision < session.revision) return;
    session = next;
    error = "";
    if (next.informationHashes?.length)
      refreshOnlineInformation(next.informationHashes);
    if (next.state === "completed") {
      open = false;
      notify(
        () => next.outcome?.residualDirectory
          ? `${uiText(next.outcome.message, next.outcome.ui)}\n${next.outcome.residualDirectory}`
          : enriched
            ? tr("online.modInfoUpdated")
            : next.preview?.noChange
              ? tr("online.alreadyUpToDateNoChanges")
              : tr("online.operationCompleted"),
        next.outcome?.residualDirectory ? "warning" : "success",
      );
      await onchanged(
        next.outcome?.scope ?? {
          revision: null,
          instanceIds: [],
          instanceFilesChanged: false,
          fileIds: [],
          groupIds: [],
          informationHashes: [],
          locationsChanged: false,
          directoriesChanged: false,
          catalog: false,
          conservative: false,
        },
      );
    } else if (next.state === "failed") {
      error =
        (next.error ? formatError(next.error) : uiText(next.outcome?.message ?? "", next.outcome?.ui)) ||
        tr("common.operationFailed");
      if (next.outcome?.residualDirectory)
        error += "\n" + tr("common.retainedAt", { path: next.outcome.residualDirectory });
    }
  }
  async function poll() {
    if (polling || !open || !currentId || session?.state !== "running") return;
    polling = true;
    const token = generation;
    try {
      const next = await online.progress(currentId);
      if (
        token !== generation ||
        !open ||
        !session ||
        next.id !== session.id ||
        next.revision < session.revision
      )
        return;
      if (next.state !== "running")
        await accept(await online.session(currentId), token);
      else {
        Object.assign(session, next);
        error = "";
      }
    } catch (e) {
      if (token === generation) error = formatError(e);
    } finally {
      polling = false;
    }
  }
  onMount(() => {
    const timer = setInterval(poll, 250);
    return () => clearInterval(timer);
  });
  async function act(action: OnlineAction) {
    if (!session || running) return;
    const token = generation;
    sending = true;
    error = "";
    try {
      await accept(await online.action(session, action), token);
    } catch (e) {
      if (token === generation) error = formatError(e);
    } finally {
      if (token === generation) sending = false;
    }
  }
  async function apply() {
    if (stage === "check" && incompatible.length && mode === "network") {
      stage = "candidates";
      await act({ kind: "find" });
    } else
      await act({
        kind: "apply",
        mode:
          stage === "candidates"
            ? "compatible"
            : mode === "all"
              ? "all"
              : "compatible",
      });
  }
</script>

<Modal bind:open {title}>
  {#snippet windowTitlebar()}<TitleBar section={showWindowTitle ? title : undefined} />{/snippet}
  {#if error}<p class="banner error" role="alert">{error}</p>{/if}
  {#if running}
    <p role="status">{uiText(session?.phase ?? "", session?.ui) || tr("online.loadingSavedModInfo")}</p>
    {#if session && session.downloadsTotal > 0}
      <DownloadProgress
        downloaded={session.downloaded}
        total={session.downloadTotal}
        completed={session.downloadsCompleted}
        count={session.downloadsTotal}
      />
    {:else}<progress aria-label={tr("common.processing")}></progress>{/if}
  {:else if session}
    {#if enriched}
      <div class="compact-list">
        {#each session.items as item}
          <article>
            <strong>{item.name}</strong><span
              >{item.error
                ? tr("online.queryFailed")
                : item.info?.exact
                  ? tr("online.updated")
                  : item.info?.manual
                    ? tr("online.linked")
                    : tr("online.unidentified")}</span
            >
          </article>
          {#if item.error}<p class="warning-text" role="status">
              {uiText(item.error.message, item.error.ui)}
            </p>{/if}
          <details>
            <summary
              >{tr("online.projectLink", { name: item.info?.projectId
                ? ` · ${platformName(item.info.platform)} · ${item.info.projectId}`
                : "" })}</summary
            >
            {#if item.message}<p class="muted">{uiText(item.message)}</p>{/if}
            <form
              onsubmit={(e) => {
                e.preventDefault();
                void act({
                  kind: "search",
                  platform:
                    searchPlatforms[item.id] ||
                    item.info?.platform ||
                    "modrinth",
                  itemId: item.id,
                  query: queries[item.id] || item.name,
                });
              }}
            >
              <Dropdown
                label={tr("online.platform")}
                value={searchPlatforms[item.id] ||
                  item.info?.platform ||
                  "modrinth"}
                onchange={(value) => (searchPlatforms[item.id] = value)}
                options={platformOptions}
              />
              <label
                >{tr("online.searchProjects")}<input
                  bind:value={queries[item.id]}
                  placeholder={item.name}
                /></label
              ><button>{tr("common.search")}</button>
            </form>
            {#each item.projects as project}<button
                onclick={() =>
                  act({
                    kind: "bind",
                    itemId: item.id,
                    project: {
                      platform: project.platform,
                      projectId: project.id,
                    },
                  })}
                >{tr("online.link", { platform: platformName(project.platform), project: project.title })}</button
              >{/each}
            {#if item.info?.manual}<button
                onclick={() => act({ kind: "unbind", itemId: item.id })}
                >{tr("online.clearManualLinkAndChooseAutomatically")}</button
              >{/if}
          </details>
        {/each}
      </div>
    {:else if stage === "candidates"}
      <p class="muted">
        {tr("online.mcModsWithoutCompatibleVersionsWill", { loader: session.targetName, version: session.environment
          ?.minecraftVersion })}
      </p>
      <div class="compact-list" aria-label={tr("online.findCompatibleMods")}>
        {#each session.items as item}
          {@const candidates = item.candidates.filter(
            (c) => c.origin !== "original" || c.id === item.selected,
          )}
          <article>
            <strong use:tooltip={item.name}>{item.name}</strong>
            {#if candidates.length && item.selected}
              <ModVersionSelect
                {candidates}
                value={item.selected}
                label={tr("online.versionOf", { name: item.name })}
                onchange={(candidateId) =>
                  act({ kind: "choose", itemId: item.id, candidateId })}
              />
            {:else}<span class="warning-text" use:tooltip={uiText(item.message)}
                >{item.status === "queryFailed"
                  ? uiText(item.message) || tr("online.queryFailedCouldNotFindA")
                  : uiText(item.message) || tr("online.noCompatibleVersion")}</span
              >{/if}
          </article>
        {/each}
      </div>
    {:else if incompatible.length}
      <ul class="compact-list incompatible" aria-label={tr("online.incompatibleMods")}>
        {#each incompatible as item}<li>{item.name}</li>{/each}
      </ul>
      <fieldset>
        <legend>{tr("online.chooseHowToHandleIncompatibleMods")}</legend>
        <label
          ><input
            type="radio"
            bind:group={mode}
            value="network"
          />{tr("online.findCompatibleVersionsOnline")}</label
        >
        <label
          ><input
            type="radio"
            bind:group={mode}
            value="compatible"
          />{tr("online.copyCompatibleOnly")}</label
        >
        <label
          ><input type="radio" bind:group={mode} value="all" />{tr("online.copyAll")}</label
        >
      </fieldset>
    {:else}<p>
        {tr("online.allSelectedModsAreCompatibleWith", { count: session.items.length, name: session.targetName })}
      </p>{/if}
  {/if}
  <div class="actions">
    <button onclick={() => (open = false)}>{tr("online.discardChanges")}</button>
    {#if enriched}<button
        class="primary"
        disabled={running || (!!error && !retryable)}
        onclick={() => act({ kind: "finish" })}>{tr("online.done")}</button
      >
    {:else}<button
        class="primary"
        disabled={running || (!!error && !retryable)}
        onclick={apply}>{retryable ? tr("online.retry") : tr("online.applyChanges")}</button
      >{/if}
  </div>
</Modal>

<style>
  progress {
    width: 100%;
    accent-color: var(--accent);
  }
  .compact-list {
    margin: 12px 0;
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    overflow: hidden;
  }
  .compact-list article {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
  }
  .compact-list article:last-child {
    border-bottom: 0;
  }
  .compact-list strong {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .compact-list span {
    max-width: 55%;
  }
  .incompatible {
    padding: 8px 12px 8px 30px;
  }
  .incompatible li {
    padding: 4px 0;
    overflow-wrap: anywhere;
  }
  fieldset {
    border: 1px solid var(--line);
    border-radius: var(--radius-panel);
    margin: 14px 0;
    padding: 12px;
  }
  fieldset label {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: 8px;
    margin: 8px 0;
  }
  fieldset input[type="radio"] {
    width: auto;
    margin: 0;
    accent-color: var(--accent);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    margin-top: 18px;
  }
  form {
    padding: 10px;
    display: flex;
    gap: 10px;
    align-items: end;
  }
</style>
