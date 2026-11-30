<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { onMount, onDestroy } from "svelte";
  import { desktop } from "../desktop";
  import { errorLabel, issueLabel } from "../i18n/instances";
  import type { InstanceRecord, ModArtifact } from "../generated/Instances";
  import type {
    ModAction,
    ModOperationPreview,
    FileOperationRecord,
  } from "../generated/ModOperations";

  let {
    instance,
    records,
    artifact,
    sessionKey = 0,
    action = $bindable<ModAction>("import"),
    disabled = false,
    operationBusy = $bindable(false),
    onchange,
  }: {
    instance: InstanceRecord;
    records: InstanceRecord[];
    artifact: ModArtifact | null;
    sessionKey?: number;
    action?: ModAction;
    disabled?: boolean;
    operationBusy?: boolean;
    onchange: () => Promise<void>;
  } = $props();
  const actions: Record<ModAction, string> = {
    import: "添加本地模组",
    remove: "移除文件",
    replace: "替换版本",
    enable: "启用",
    disable: "禁用",
    copy: "复制到实例",
    move: "移动到实例",
    restore: "恢复原状态",
  };
  const states: Record<string, string> = {
    planned: "已记录计划",
    prepared: "已准备",
    applying: "执行中断，需核对恢复",
    completed: "已完成",
    failed: "失败，游戏文件未改变",
    cancelled: "已取消",
    recoveryRequired: "部分完成，需恢复",
  };
  let source = $state("");
  let target = $state("");
  let preview = $state<ModOperationPreview | null>(null);
  let result = $state<FileOperationRecord | null>(null);
  let history = $state<FileOperationRecord[]>([]);
  let error = $state("");
  let acknowledged = $state<string[]>([]);
  let confirmedStopped = $state(false);
  let policyConfirm = $state(false);
  let abandonConfirm = $state("");
  let cancelRequested = $state(false);
  let phase = $state("");
  let restoreId = $state<string | null>(null);
  let stopped = false;
  let revision = 0;
  let instanceKey = "";
  let lastArtifact = "";
  let lastInstanceId = "";
  const unknownCodes = $derived([
    ...new Set(
      preview?.impacts
        .filter((i) => i.level === "unknown")
        .map((i) => i.code) ?? [],
    ),
  ]);
  const blocked = $derived(
    preview?.impacts.some((i) => i.level === "block") ?? false,
  );
  const allowed = $derived(
    preview &&
      !blocked &&
      confirmedStopped &&
      unknownCodes.every((code) => acknowledged.includes(code)),
  );
  const visibleHistory = $derived(
    history.filter((r) =>
      r.steps.some((s) => s.rootIdentity === instance.physicalIdentity),
    ),
  );
  const needsSource = $derived(action === "import" || action === "replace");
  const needsTarget = $derived(action === "copy" || action === "move");

  onMount(() => {
    void loadHistory();
  });
  onDestroy(() => {
    stopped = true;
    revision++;
  });
  $effect(() => {
    const key = `${instance.id}:${sessionKey}`;
    if (instance.id !== lastInstanceId) {
      source = "";
      target = "";
      lastInstanceId = instance.id;
    }
    const selected = artifact?.id ?? "";
    if (key !== instanceKey || selected !== lastArtifact) {
      if (key !== instanceKey) result = null;
      instanceKey = key;
      lastArtifact = selected;
      preview = null;
      acknowledged = [];
      confirmedStopped = false;
      policyConfirm = false;
      if (!artifact && action !== "import") action = "import";
      if (artifact && (action === "enable" || action === "disable"))
        action = artifact.enabled ? "disable" : "enable";
    }
  });
  function invalidate() {
    preview = null;
    acknowledged = [];
    confirmedStopped = false;
    error = "";
    revision++;
  }
  async function loadHistory() {
    try {
      const items = await desktop.modHistory();
      if (!stopped) history = items;
    } catch (cause) {
      if (!stopped) error = errorLabel(cause);
    }
  }
  async function setPolicy() {
    operationBusy = true;
    error = "";
    try {
      await desktop.writePolicy(instance.id, !instance.readOnly);
      policyConfirm = false;
      invalidate();
      await onchange();
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      operationBusy = false;
    }
  }
  async function pick() {
    operationBusy = true;
    try {
      const file = await desktop.pickJar();
      if (file) {
        source = file;
        invalidate();
      }
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      operationBusy = false;
    }
  }
  async function plan(recoveryId: string | null = null) {
    if (operationBusy || disabled) return;
    restoreId = recoveryId;
    const current = ++revision;
    operationBusy = true;
    error = "";
    preview = null;
    phase = "正在读取模组并检查操作影响…";
    acknowledged = [];
    confirmedStopped = false;
    try {
      const value = await desktop.previewMod({
        action: recoveryId ? "restore" : action,
        instanceId: instance.id,
        artifactId: artifact?.id ?? null,
        targetInstanceId: needsTarget ? target : null,
        sourceFile: needsSource ? source.trim() : null,
        restoreOperationId: recoveryId,
      });
      if (!stopped && revision === current) preview = value;
    } catch (cause) {
      if (!stopped && revision === current) error = errorLabel(cause);
    } finally {
      operationBusy = false;
      phase = "";
    }
  }
  async function execute() {
    if (!preview || !allowed) return;
    const id = preview.id;
    operationBusy = true;
    cancelRequested = false;
    error = "";
    result = null;
    try {
      phase = "正在执行文件操作，可请求取消…";
      const previousScans = new Map<string, string | undefined>();
      for (const id of new Set(preview.steps.map((s) => s.instanceId))) {
        previousScans.set(id, (await desktop.scanState(id))?.id);
      }
      result = await desktop.executeMod(id, acknowledged, confirmedStopped);
      preview = null;
      await loadHistory();
      phase = "文件操作已结束，正在刷新受影响的模组清单…";
      // 等待后台重建索引，界面随后读取实际结果。
      const ids = [
        ...new Set(
          result.steps.filter((s) => s.applied).map((s) => s.instanceId),
        ),
      ];
      const deadline = Date.now() + 60000;
      for (const id of ids) {
        let scan = await desktop.scanState(id);
        if (!result.noChange && (!scan || scan.id === previousScans.get(id))) {
          try {
            scan = await desktop.scan(id, () => {});
          } catch (cause) {
            error = `文件操作已结束，自动刷新清单失败：${errorLabel(cause)}。请稍后重新扫描。`;
          }
        }
        while (!stopped && scan?.state === "running" && Date.now() < deadline) {
          await new Promise((resolve) => setTimeout(resolve, 400));
          scan = await desktop.scanState(id);
        }
        if (scan?.errorCode) error = issueLabel(scan.errorCode);
        if (scan?.state === "running")
          error = "文件操作已结束，索引仍在扫描；请稍后重新扫描。";
      }
      if (!stopped) await onchange();
    } catch (cause) {
      error = errorLabel(cause);
      preview = null;
      await loadHistory();
    } finally {
      operationBusy = false;
      phase = "";
    }
  }
  async function cancel() {
    if (!preview) return;
    try {
      cancelRequested = await desktop.cancelMod(preview.id);
    } catch (cause) {
      error = errorLabel(cause);
    }
  }
  async function abandon(id: string) {
    operationBusy = true;
    error = "";
    try {
      await desktop.abandonMod(id);
      abandonConfirm = "";
      await loadHistory();
      await onchange();
    } catch (cause) {
      error = errorLabel(cause);
    } finally {
      operationBusy = false;
    }
  }
  function checkUnknown(code: string, checked: boolean) {
    acknowledged = checked
      ? [...acknowledged, code]
      : acknowledged.filter((c) => c !== code);
  }
  const actionOptions = $derived.by(() => {
    const options: { value: ModAction; label: string }[] = [
      { value: "import", label: "添加本地模组" },
    ];
    if (artifact)
      options.push(
        { value: "remove", label: "移除选中文件" },
        { value: "replace", label: "替换选中文件版本" },
        {
          value: artifact.enabled ? "disable" : "enable",
          label: artifact.enabled ? "禁用选中文件" : "启用选中文件",
        },
        { value: "copy", label: "复制到其他实例" },
        { value: "move", label: "移动到其他实例" },
      );
    return options;
  });
</script>

<section class="operations" aria-labelledby="mod-operations-title">
  <div class="heading">
    <div>
      <h2 id="mod-operations-title">管理模组文件</h2>
      <p class="muted">
        选择文件与操作，核对影响后确认执行。删除、替换和移动均保留恢复记录。
      </p>
    </div>
    <button
      disabled={disabled || operationBusy}
      onclick={() => {
        policyConfirm = !policyConfirm;
      }}
      data-testid="write-policy"
      >{instance.readOnly ? "允许修改模组…" : "恢复只读"}</button
    >
  </div>
  {#if policyConfirm}<div class="confirmation" role="status">
      <p>
        {instance.readOnly
          ? `允许 MMCM 修改“${instance.name}”中的模组文件；每次操作仍需预览并确认。`
          : `将“${instance.name}”恢复为只读。`}
      </p>
      <button
        disabled={operationBusy || disabled}
        onclick={setPolicy}
        data-testid="confirm-write-policy"
        >{instance.readOnly ? "确认允许修改" : "确认恢复只读"}</button
      ><button
        disabled={operationBusy}
        onclick={() => {
          policyConfirm = false;
        }}>取消</button
      >
    </div>{/if}
  <form
    onsubmit={(event) => {
      event.preventDefault();
      void plan();
    }}
  >
    <div class="inputs">
      <Dropdown
        label="操作"
        bind:value={action}
        onchange={invalidate}
        disabled={operationBusy || disabled}
        testId="mod-action"
        options={actionOptions}
      />
      {#if needsSource}<label
          >本地 JAR 路径<input
            bind:value={source}
            oninput={invalidate}
            required
            maxlength="32768"
            disabled={operationBusy || disabled}
            placeholder="选择或输入 .jar 文件的绝对路径"
            data-testid="jar-path"
          /></label
        ><button
          type="button"
          disabled={operationBusy || disabled}
          onclick={pick}>选择 JAR</button
        >{/if}
      {#if needsTarget}<Dropdown
          label="目标实例"
          bind:value={target}
          onchange={invalidate}
          disabled={operationBusy || disabled}
          searchable
          testId="mod-target"
          placeholder="选择目标实例"
          options={records
            .filter(
              (item) => item.physicalIdentity !== instance.physicalIdentity,
            )
            .map((item) => ({
              value: item.id,
              label: item.name,
              description: `${item.environment.minecraftVersion ?? "未知版本"}${item.readOnly ? "（只读）" : ""}`,
            }))}
        />{/if}
      <button
        disabled={operationBusy ||
          disabled ||
          (needsSource && !source.trim()) ||
          (needsTarget && !target) ||
          (action !== "import" && !artifact)}
        data-testid="preview-mod">预览影响</button
      >
    </div>
    {#if artifact && action !== "import"}<p class="path">
        选中文件：{artifact.relativePath} · {artifact.enabled
          ? "已启用"
          : "已禁用"}
      </p>{:else if !artifact}<p class="muted hint">
        在下方清单中选择文件，可移除、替换、启停或转移。
      </p>{/if}
  </form>
  {#if error}<p class="failure" role="alert" data-testid="mod-operation-error">
      {error}
    </p>{/if}
  {#if phase}<p class="muted" role="status">{phase}</p>{/if}
  {#if preview}<div class="preview" data-testid="mod-preview">
      <h3>
        {actions[preview.action]} · {preview.noChange ? "文件无变化" : "待确认"}
      </h3>
      <p class="muted">
        受影响 Mod ID：{preview.affectedModIds.join("、") || "未识别"} · 快照预计
        {(Number(preview.snapshotBytes) / 1024).toFixed(1)} KiB（执行时还需暂存空间）
      </p>
      <ol class="steps">
        {#each preview.steps as step}<li>
            <strong
              >{records.find((r) => r.id === step.instanceId)?.name ??
                step.instanceRoot}</strong
            ><span class="path">{step.relativePath}</span><span
              >{step.beforeSha256 === step.afterSha256
                ? "保持原文件"
                : !step.afterSha256
                  ? "移除（保留快照）"
                  : !step.beforeSha256
                    ? "新增文件"
                    : "替换文件"}</span
            >
            <details>
              <summary>路径与指纹</summary>
              <p class="path">{step.instanceRoot}</p>
              <p class="hash">
                原：{step.beforeSha256 ?? "不存在"}<br
                />目标：{step.afterSha256 ?? "不存在"}
              </p>
            </details>
          </li>{/each}
      </ol>
      {#each preview.impacts as impact}<p
          class="impact"
          class:block={impact.level === "block"}
          class:unknown={impact.level === "unknown"}
        >
          {impact.level === "block"
            ? "阻断"
            : impact.level === "unknown"
              ? "待确认"
              : "提示"}：{impact.message}
        </p>{/each}
      {#if !blocked}
        {#each unknownCodes as code}<label class="check"
            ><input
              type="checkbox"
              checked={acknowledged.includes(code)}
              onchange={(e) => checkUnknown(code, e.currentTarget.checked)}
              disabled={operationBusy}
            />我已核对并接受“{preview.impacts.find((i) => i.code === code)
              ?.message}”所列未知项</label
          >{/each}
        <label class="check"
          ><input
            type="checkbox"
            bind:checked={confirmedStopped}
            disabled={operationBusy}
            data-testid="confirm-game-stopped"
          />我确认涉及的实例游戏已停止，并已核对以上文件改动</label
        >
      {/if}
      <div class="buttons">
        <button
          class="primary"
          disabled={operationBusy || !allowed}
          onclick={execute}
          data-testid="execute-mod"
          >{preview.noChange ? "确认核对结果" : "确认执行文件改动"}</button
        ><button
          disabled={operationBusy}
          onclick={() => plan(preview?.action === "restore" ? restoreId : null)}
          >重新检测</button
        ><button disabled={operationBusy} onclick={invalidate}>收起计划</button
        >{#if operationBusy}<button onclick={cancel}
            >{cancelRequested ? "已请求取消" : "请求取消操作"}</button
          >{/if}
      </div>
    </div>{/if}
  {#if result}<div class="result" aria-live="polite" data-testid="mod-result">
      <h3>
        {actions[result.action]}：{result.noChange &&
        result.state === "completed"
          ? "无变化"
          : (states[result.state] ?? result.state)}
      </h3>
      {#if result.errorCode}<p class="failure">
          {issueLabel(result.errorCode)}
        </p>{/if}
      {#each result.steps as step}<p class="path">
          {records.find((r) => r.id === step.instanceId)?.name ??
            step.instanceRoot} / {step.relativePath} · {step.applied
            ? "已落实"
            : step.beforeSha256 === step.afterSha256
              ? "无变化"
              : "未完成，恢复时核对实际文件"}
        </p>{/each}
    </div>{/if}
  <details class="history" data-testid="mod-history">
    <summary>模组操作历史与恢复（{visibleHistory.length}）</summary>
    <button disabled={operationBusy} onclick={loadHistory}>刷新记录</button>
    {#if !visibleHistory.length}<p class="muted">尚无模组文件操作记录。</p>{/if}
    {#each visibleHistory as record (record.id)}<div class="history-item">
        <strong
          >{actions[record.action]} · {states[record.state] ??
            record.state}</strong
        ><small
          >{new Date(Number(record.createdAtUnixMs)).toLocaleString(
            "zh-CN",
          )}</small
        >
        {#each record.steps as step}<p class="path">
            {records.find((r) => r.id === step.instanceId)?.name ??
              step.instanceRoot} / {step.relativePath} · {step.applied
              ? "已落实"
              : "未记录落实"}
          </p>{/each}
        {#if record.errorCode}<p class="failure">
            {issueLabel(record.errorCode)}
          </p>{/if}
        {#if record.restoredBy}<p class="muted">
            已由后续恢复操作处理
          </p>{:else if record.state !== "cancelled" && !record.noChange}<button
            disabled={operationBusy || disabled}
            onclick={() => plan(record.id)}>预览恢复原状态</button
          >{/if}
        {#if ["planned", "prepared", "applying", "recoveryRequired"].includes(record.state)}<button
            disabled={operationBusy || disabled}
            onclick={() => {
              abandonConfirm = record.id;
            }}>保留当前文件…</button
          >{/if}
        {#if abandonConfirm === record.id}<div class="confirmation">
            <p>
              确认保留当前文件并解除恢复阻断？这不会还原文件；原日志与快照保留。
            </p>
            <button disabled={operationBusy} onclick={() => abandon(record.id)}
              >确认保留当前文件</button
            ><button
              disabled={operationBusy}
              onclick={() => {
                abandonConfirm = "";
              }}>取消</button
            >
          </div>{/if}
      </div>{/each}
  </details>
</section>

<style>
  .operations {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 20px;
    display: grid;
    gap: 14px;
  }
  .heading {
    display: flex;
    gap: 16px;
    align-items: center;
    justify-content: space-between;
  }
  .inputs {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: end;
  }
  .inputs label {
    flex: 1;
    min-width: 190px;
  }
  .inputs label:first-child {
    flex: 0 1 205px;
  }
  .hint,
  form .path {
    margin-top: 8px;
  }
  .preview,
  .result {
    display: grid;
    gap: 10px;
    border-top: 1px solid var(--border);
    padding-top: 14px;
  }
  .steps {
    margin: 0;
    padding-left: 24px;
    display: grid;
    gap: 10px;
  }
  .steps li > span {
    display: block;
  }
  .impact {
    padding: 9px 12px;
    border-left: 3px solid var(--accent);
    background: var(--accent-subtle);
  }
  .impact.block,
  .failure {
    color: var(--error);
    background: var(--error-bg);
  }
  .impact.block {
    border-color: var(--error);
  }
  .impact.unknown,
  .confirmation {
    color: var(--warning);
    background: var(--warning-bg);
  }
  .impact.unknown {
    border-color: var(--warning);
  }
  .check {
    display: flex;
    align-items: start;
    gap: 10px;
    color: var(--text);
  }
  .check input {
    width: 18px;
    min-width: 18px;
    min-height: 18px;
    height: 18px;
    margin-top: 3px;
    accent-color: var(--accent);
  }
  .buttons {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .confirmation {
    padding: 14px;
    border-radius: 5px;
  }
  .confirmation button {
    margin: 8px 8px 0 0;
  }
  .failure {
    padding: 9px;
    overflow-wrap: anywhere;
  }
  .history-item {
    border-top: 1px solid var(--border);
    margin-top: 14px;
    padding-top: 12px;
    display: grid;
    gap: 6px;
  }
  .history-item > button,
  .history > button {
    justify-self: start;
    margin-top: 6px;
  }
  summary {
    cursor: pointer;
    padding: 5px 0;
  }
  @media (max-width: 720px) {
    .heading {
      align-items: start;
      flex-direction: column;
    }
  }
</style>
