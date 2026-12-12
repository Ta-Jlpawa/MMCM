<script lang="ts">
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
      ? "补充模组信息"
      : stage === "candidates"
        ? "补全模组"
        : incompatible.length
          ? "存在未适配模组"
          : "确认应用模组",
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
        next.outcome?.residualDirectory
          ? `${next.outcome.message}\n${next.outcome.residualDirectory}`
          : enriched
            ? "模组信息已更新"
            : next.preview?.noChange
              ? "已一致，无需修改"
              : "操作完成",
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
        (next.error ? formatError(next.error) : next.outcome?.message) ||
        "操作失败";
      if (next.outcome?.residualDirectory)
        error += `\n保留位置：${next.outcome.residualDirectory}`;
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
    <p role="status">{session?.phase || "读取已保存的模组信息…"}</p>
    {#if session && session.downloadsTotal > 0}
      <DownloadProgress
        downloaded={session.downloaded}
        total={session.downloadTotal}
        completed={session.downloadsCompleted}
        count={session.downloadsTotal}
      />
    {:else}<progress aria-label="正在处理"></progress>{/if}
  {:else if session}
    {#if enriched}
      <div class="compact-list">
        {#each session.items as item}
          <article>
            <strong>{item.name}</strong><span
              >{item.error
                ? "查询失败"
                : item.info?.exact
                  ? "已更新"
                  : item.info?.manual
                    ? "已关联项目"
                    : "未识别"}</span
            >
          </article>
          {#if item.error}<p class="warning-text" role="status">
              {item.error.message}
            </p>{/if}
          <details>
            <summary
              >项目关联{item.info?.projectId
                ? ` · ${platformName(item.info.platform)} · ${item.info.projectId}`
                : ""}</summary
            >
            {#if item.message}<p class="muted">{item.message}</p>{/if}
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
                label="平台"
                value={searchPlatforms[item.id] ||
                  item.info?.platform ||
                  "modrinth"}
                onchange={(value) => (searchPlatforms[item.id] = value)}
                options={platformOptions}
              />
              <label
                >搜索项目<input
                  bind:value={queries[item.id]}
                  placeholder={item.name}
                /></label
              ><button>搜索</button>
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
                >关联 {platformName(project.platform)} · {project.title}</button
              >{/each}
            {#if item.info?.manual}<button
                onclick={() => act({ kind: "unbind", itemId: item.id })}
                >清除人工关联，恢复自动选择</button
              >{/if}
          </details>
        {/each}
      </div>
    {:else if stage === "candidates"}
      <p class="muted">
        {session.targetName} · MC {session.environment
          ?.minecraftVersion}。没有兼容版本的模组将跳过。
      </p>
      <div class="compact-list" aria-label="补全模组列表">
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
                label={`${item.name}的版本`}
                onchange={(candidateId) =>
                  act({ kind: "choose", itemId: item.id, candidateId })}
              />
            {:else}<span class="warning-text" use:tooltip={item.message}
                >{item.status === "queryFailed"
                  ? item.message || "查询失败，未取得兼容版本"
                  : item.message || "不存在兼容版本"}</span
              >{/if}
          </article>
        {/each}
      </div>
    {:else if incompatible.length}
      <ul class="compact-list incompatible" aria-label="不兼容模组列表">
        {#each incompatible as item}<li>{item.name}</li>{/each}
      </ul>
      <fieldset>
        <legend>选择未适配项处理</legend>
        <label
          ><input
            type="radio"
            bind:group={mode}
            value="network"
          />联网补全不兼容项</label
        >
        <label
          ><input
            type="radio"
            bind:group={mode}
            value="compatible"
          />仅复制兼容项</label
        >
        <label
          ><input type="radio" bind:group={mode} value="all" />复制全部</label
        >
      </fieldset>
    {:else}<p>
        所选 {session.items.length} 个模组与「{session.targetName}」的实例环境兼容，是否应用？
      </p>{/if}
  {/if}
  <div class="actions">
    <button onclick={() => (open = false)}>取消更改</button>
    {#if enriched}<button
        class="primary"
        disabled={running || (!!error && !retryable)}
        onclick={() => act({ kind: "finish" })}>完成</button
      >
    {:else}<button
        class="primary"
        disabled={running || (!!error && !retryable)}
        onclick={apply}>{retryable ? "重试应用" : "应用更改"}</button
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
