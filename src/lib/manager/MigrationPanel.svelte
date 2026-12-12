<script lang="ts">
  import Dropdown from "../components/Dropdown.svelte";
  const rootOptions: { value: MigrationRoot; label: string }[] = [
    { value: "instance", label: "实例目录" },
    { value: "gameRoot", label: "所属游戏根目录" },
  ];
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
  title="迁移设置与数据"
  busy={session.working || session.running}
  windowTitlebar={windowBar}
>
  <div class="migration-body">
    {#if session.error}<p class="banner error" role="alert">
        {session.error}
      </p>{/if}
    {#if session.confirming && session.preview}
      <h3>以下目标已有内容</h3>
      <p>继续后将完整替换列出的项目，目标中的旧文件不会合并保留。</p>
      <div class="migration-conflicts">
        {#each session.preview.conflicts as path}<p class="mono">
            {path}
          </p>{/each}
      </div>
      <div class="migration-footer">
        <button
          onclick={() => {
            session.confirming = false;
          }}>取消操作</button
        ><button class="primary" onclick={() => session.execute(true)}
          >继续并替换</button
        >
      </div>
    {:else}
      <fieldset
        disabled={session.working || session.running}
        class="migration-fields"
      >
        <div class="migration-location">
          <strong>来源：{source.name}</strong>
          {#if session.rootFor(source.id)}<Dropdown
              label="来源数据位置"
              bind:value={session.sourceRoot}
              options={rootOptions}
              onchange={() => void session.discover()}
            />{/if}
          <small class="mono"
            >{session.discovery?.directory || source.directory}</small
          >
        </div>
        <Dropdown
          label="目标实例"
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
          placeholder="选择目标实例"
          searchPlaceholder="搜索实例名称或目录…"
          onchange={() => {
            session.targetRoot = session.defaultRoot(session.targetId);
            session.changed();
          }}
        />
        {#if session.rootFor(session.targetId)}<Dropdown
            label="目标数据位置"
            bind:value={session.targetRoot}
            options={rootOptions}
            onchange={session.changed}
          />{/if}
        <small class="mono">{session.targetPath || "没有其他已登记实例"}</small>
        <div class="migration-mode">
          <label class="check"
            ><input
              type="radio"
              bind:group={session.mode}
              value="copy"
              onchange={() => {
                session.outcome = null;
              }}
            />复制文件</label
          ><label class="check"
            ><input
              type="radio"
              bind:group={session.mode}
              value="move"
              onchange={() => {
                session.outcome = null;
              }}
            />移动文件</label
          ><InfoHint
            label="迁移方式"
            text="仅搬运文件，不转换格式或检查版本兼容性。请先关闭来源与目标游戏；移动成功后删除已迁移的源内容。共用游戏目录的实例会一起受到影响。"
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
                  aria-label={`搜索${category.name}`}
                  placeholder="搜索名称"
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
                    }}>全选筛选结果</button
                  ><button
                    type="button"
                    onclick={() => {
                      const categoryIds = new Set(items.map((i) => i.id));
                      session.setSelection(
                        session.selected.filter((id) => !categoryIds.has(id)),
                      );
                    }}>清空选择</button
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
                        >{item.name}{#if item.error}<small>{item.error}</small
                          >{/if}</span
                      ></label
                    >{:else}<p class="muted">没有可选内容</p>{/each}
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
                  >{:else}<span class="muted">{category.name} · 未发现文件</span
                  >{/each}
                {#if category.id === "dh"}<InfoHint
                    label="地平线数据"
                    text="迁移全部默认目录内的区块数据及数据库日志。已选存档内的数据不重复搬运；目标没有同名存档时跳过对应单人数据，并保留源文件。"
                  />{:else if category.id === "xaero"}<InfoHint
                    label="Xaero数据"
                    text="迁移新旧默认目录的地图、路标与名称等关联信息，不迁移config目录的模组配置，不进行新旧格式转换。"
                  />{/if}
              </div>
            {/if}
          {/each}
        </div>
        <button type="button" onclick={session.discover}>重新发现内容</button>
      </fieldset>
      {#each session.discovery?.notices || [] as notice}<p class="muted">
          {notice}
        </p>{/each}
      {#each session.outcome?.skipped || session.estimate.skipped as skipped}<p
          class="migration-notice"
        >
          {skipped}
        </p>{/each}
      {#each session.outcome?.residuals || [] as residual}<p
          class="banner error mono"
        >
          恢复或清理材料：{residual}
        </p>{/each}
      <div class="migration-footer">
        {#if session.working || session.running}<div
            class="migration-progress"
            role="status"
          >
            <span
              >{session.progress?.phase || "正在检查…"}{#if session.cancelling}
                · 正在取消{/if}</span
            >{#if session.running && Number(session.progress?.totalBytes) > 0}<progress
                max="100"
                value={session.percent}
              ></progress><small
                >{session.percent.toFixed(1)}% · {session.progress?.completed ||
                  0}/{session.progress?.total || 0} 项</small
              >{:else}<progress></progress>{/if}
          </div>
          <button disabled={session.cancelling} onclick={session.cancel}
            >取消迁移</button
          >
        {:else}<span class="muted"
            >已选 {session.selected.length} 项 · {session.size(
              session.estimate.bytes,
            )} / {session.estimate.files}
            个文件</span
          ><button onclick={() => (session.open = false)}
            >{session.outcome?.success ? "关闭" : "取消"}</button
          ><button
            class="primary"
            disabled={!session.discovery ||
              !session.targetId ||
              !session.selected.length ||
              session.outcome?.success}
            onclick={session.prepare}
            >{session.error ? "重新检查并迁移" : "开始迁移"}</button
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
