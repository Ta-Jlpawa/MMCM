import { tr } from "../i18n";
import { invoke } from "@tauri-apps/api/core";
import { notify } from "../components/toasts";
import type { ChangeScope } from "../generated/Commands";
import type {
  PackEstimate,
  PackDecision,
  PackEntryPage,
  PackExecuteOptions,
  PackFormat,
  PackInspection,
  PackInspectRequest,
  PackPicker,
  PackProgress,
  PackSelection,
} from "../generated/Modpack";
import { formatError } from "./errors";

const terminal = (view: PackProgress) =>
  ["completed", "cancelled", "failed"].includes(view.state);
const delay = (ms: number) =>
  new Promise<void>((resolve) => setTimeout(resolve, ms));
export const pickPackFile = (kind: PackPicker, output?: { format: PackFormat; name: string; version: string }) =>
  invoke<PackSelection | null>("pack_pick", {
    kind,
    format: output?.format ?? null,
    name: output?.name ?? null,
    version: output?.version ?? null,
  });

export class ModpackSession {
  plan = $state<PackInspection | null>(null);
  view = $state<PackProgress | null>(null);
  page = $state<PackEntryPage>({ entries: [], total: 0 });
  parent = $state("");
  offset = $state(0);
  selected = $state<string[]>([]);
  estimateValue = $state<PackEstimate>({ files: 0, bytes: 0 });
  taskName = $state("");
  exportSummary = $state<PackEstimate | null>(null);
  private estimateKey = "";
  private estimating: string | null = null;
  private estimateTimer: ReturnType<typeof setTimeout> | null = null;
  estimate() {
    if (this.plan?.importing) return;
    const id = this.plan?.id,
      selected = [...this.selected];
    if (!id || this.view || this.running) return;
    const key = JSON.stringify([id, selected]);
    if (key === this.estimateKey) return;
    this.estimateKey = key;
    if (this.estimateTimer) clearTimeout(this.estimateTimer);
    const perform = async () => {
      if (key !== this.estimateKey) return;
      if (this.estimating === id) {
        this.estimateTimer = setTimeout(perform, 100);
        return;
      }
      this.estimating = id;
      try {
        const result = await invoke<PackEstimate>("pack_estimate", {
          id,
          selected,
        });
        if (this.plan?.id === id && key === this.estimateKey)
          this.estimateValue = result;
      } catch (e) {
        if (this.plan?.id === id && key === this.estimateKey)
          this.error = formatError(e);
      } finally {
        if (this.estimating === id) this.estimating = null;
      }
    };
    this.estimateTimer = setTimeout(perform, 120);
  }
  error = $state("");
  inspecting = $state(false);
  running = $state(false);
  responding = $state(false);
  private generation = 0;
  private pendingId: string | undefined;
  private pageGeneration = 0;
  private starting: Promise<PackProgress> | null = null;
  private worker: Promise<void> | null = null;
  private accept(view: PackProgress) {
    if (view.id !== this.plan?.id) return;
    if (
      this.view &&
      (view.revision < this.view.revision || terminal(this.view))
    )
      return;
    if (view.question?.kind === "export" && view.revision !== this.view?.revision) {
      const { files, bytes } = view.question;
      this.exportSummary = { files, bytes };
    }
    this.view = view;
  }
  constructor(private changed: (scope: ChangeScope) => Promise<void>) {}

  async inspect(request: PackInspectRequest) {
    if (this.running) return;
    // 先确定请求代次，再释放旧计划。切页或再次选择会使整个异步流程失效。
    const generation = ++this.generation;
    this.inspecting = true;
    try {
      await this.reset();
      if (generation !== this.generation) return;
      const plan = await invoke<PackInspection>("pack_inspect", { request });
      if (generation !== this.generation || plan.importing !== (request.kind === "import")) {
        await invoke("pack_release", { id: plan.id });
        return;
      }
      this.pendingId = plan.id;
      if (!plan.importing) {
        const [defaults, page] = await Promise.all([
          invoke<string[]>("pack_defaults", { id: plan.id }),
          this.entries(plan.id, "", 0),
        ]);
        if (generation !== this.generation) return;
        this.selected = defaults;
        this.page = page;
      }
      // 只有来源、默认选项和首屏来自同一计划时才展示。
      this.estimateValue = { files: plan.selected, bytes: plan.bytes };
      this.plan = plan;
      this.pendingId = undefined;
      return this.plan;
    } catch (e) {
      if (generation === this.generation) this.error = formatError(e);
    } finally {
      if (generation === this.generation) {
        this.inspecting = false;
        if (this.pendingId) {
          void invoke("pack_release", { id: this.pendingId }).catch(console.error);
          this.pendingId = undefined;
        }
      }
    }
  }
  private entries(id: string, parent: string, offset: number) {
    return invoke<PackEntryPage>("pack_entries", { id, parent, offset, limit: 40 });
  }
  async browse(parent: string, offset = 0) {
    if (!this.plan) return;
    const id = this.plan.id,
      generation = ++this.pageGeneration;
    try {
      const page = await this.entries(id, parent, offset);
      if (id === this.plan?.id && generation === this.pageGeneration) {
        this.page = page;
        this.parent = parent;
        this.offset = offset;
      }
    } catch (e) {
      if (generation === this.pageGeneration) this.error = formatError(e);
    }
  }
  toggle(id: string) {
    // 整目录选中后由目录代表其所有子项，取消时不再残留原先的默认选项。
    const others = this.selected.filter(x => x !== id && !x.startsWith(id + "/"));
    this.selected = this.selected.includes(id) ? others : [...others, id];
  }
  inherited(id: string) {
    return this.selected.some((parent) => id.startsWith(parent + "/"));
  }
  async start(options: PackExecuteOptions) {
    if (!this.plan || this.running || this.inspecting || this.plan.importing !== (options.kind === "import")) return;
    this.stopEstimate();
    const id = this.plan.id;
    this.taskName = options.kind === "export" ? options.metadata.name.trim() : this.plan.metadata.name;
    this.running = true;
    this.error = "";
    this.starting = invoke<PackProgress>("pack_execute", { id, options });
    this.worker = this.follow(id, this.starting);
    await this.worker;
  }
  private async follow(id: string, starting: Promise<PackProgress>) {
    try {
      this.accept(await starting);
      while (this.view && !terminal(this.view)) {
        // 检查和压缩可能很快，导出进行时提高采样频率，等待确认时仍低频轮询。
        await delay(!this.plan?.importing && !this.view.question ? 120 : 300);
        try {
          this.accept(await invoke<PackProgress>("pack_snapshot", { id }));
        } catch (e) {
          this.error = formatError(e);
          await delay(800);
        }
      }
      if (this.view?.outcome) {
        const outcome = this.view.outcome;
        notify(
          () => outcome.instanceId
            ? (outcome.skippedMods.length ? tr("modpacks.skipped", { count: outcome.skippedMods.length }) : tr("modpacks.imported"))
            : tr("modpacks.modpackExported"),
        );
        if (outcome.scope.catalog) await this.changed(outcome.scope);
      }
    } catch (e) {
      this.error = formatError(e);
    } finally {
      this.running = false;
      this.starting = null;
    }
  }
  async respond(decision: PackDecision) {
    if (!this.view?.question || this.responding) return;
    const { id, revision } = this.view;
    const generation = this.generation;
    this.responding = true;
    this.error = "";
    try {
      await invoke("pack_respond", { id, revision, decision });
      if (generation !== this.generation) return;
      const view = await invoke<PackProgress>("pack_snapshot", { id });
      if (generation === this.generation) this.accept(view);
    } catch (e) {
      if (generation === this.generation) this.error = formatError(e);
    } finally {
      if (generation === this.generation) this.responding = false;
    }
  }
  async cancel() {
    if (!this.running || !this.plan) return;
    const id = this.plan.id;
    await this.starting?.catch(() => {});
    await invoke("pack_cancel", { id });
    await this.worker;
  }
  async clear() {
    const generation = ++this.generation;
    if (this.running) await this.cancel();
    if (generation !== this.generation) return;
    this.inspecting = false;
    await this.reset();
  }
  private stopEstimate() {
    this.estimateKey = "";
    if (this.estimateTimer) clearTimeout(this.estimateTimer);
    this.estimateTimer = null;
  }
  private reset() {
    ++this.pageGeneration;
    this.stopEstimate();
    this.estimateValue = { files: 0, bytes: 0 };
    const id = this.plan?.id ?? this.pendingId;
    this.pendingId = undefined;
    this.plan = null;
    this.view = null;
    this.taskName = "";
    this.exportSummary = null;
    this.selected = [];
    this.error = "";
    this.responding = false;
    this.page = { entries: [], total: 0 };
    this.parent = "";
    this.offset = 0;
    if (id) return invoke<void>("pack_release", { id });
  }
}
