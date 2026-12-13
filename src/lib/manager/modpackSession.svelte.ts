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
export const pickPackFile = (kind: PackPicker, format?: PackFormat) =>
  invoke<PackSelection | null>("pack_pick", { kind, format: format ?? null });

export class ModpackSession {
  plan = $state<PackInspection | null>(null);
  view = $state<PackProgress | null>(null);
  page = $state<PackEntryPage>({ entries: [], total: 0 });
  parent = $state("");
  offset = $state(0);
  selected = $state<string[]>([]);
  estimateValue = $state<PackEstimate>({ files: 0, bytes: 0 });
  private estimateKey = "";
  private estimateRunning = false;
  private estimateTimer: ReturnType<typeof setTimeout> | null = null;
  estimate() {
    if (this.plan?.importing) return;
    const id = this.plan?.id,
      selected = [...this.selected];
    if (!id || this.view) return;
    const key = JSON.stringify([id, selected]);
    if (key === this.estimateKey) return;
    this.estimateKey = key;
    if (this.estimateTimer) clearTimeout(this.estimateTimer);
    const perform = async () => {
      if (this.estimateRunning) {
        this.estimateTimer = setTimeout(perform, 100);
        return;
      }
      if (key !== this.estimateKey) return;
      this.estimateRunning = true;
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
        this.estimateRunning = false;
      }
    };
    this.estimateTimer = setTimeout(perform, 120);
  }
  error = $state("");
  inspecting = $state(false);
  running = $state(false);
  responding = $state(false);
  private generation = 0;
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
    this.view = view;
  }
  constructor(private changed: (scope: ChangeScope) => Promise<void>) {}

  async inspect(request: PackInspectRequest) {
    await this.clear();
    const generation = ++this.generation;
    this.inspecting = true;
    try {
      const plan = await invoke<PackInspection>("pack_inspect", { request });
      if (generation !== this.generation) {
        await invoke("pack_release", { id: plan.id });
        return;
      }
      this.plan = plan;
      this.estimateValue = { files: plan.selected, bytes: plan.bytes };
      if (plan.importing) return;
      const defaults = await invoke<string[]>("pack_defaults", { id: plan.id });
      if (generation !== this.generation) return;
      this.selected = defaults;
      await this.browse("", 0);
    } catch (e) {
      if (generation === this.generation) this.error = formatError(e);
    } finally {
      if (generation === this.generation) this.inspecting = false;
    }
  }
  async browse(parent: string, offset = 0) {
    if (!this.plan) return;
    const id = this.plan.id,
      generation = ++this.pageGeneration;
    try {
      const page = await invoke<PackEntryPage>("pack_entries", {
        id,
        parent,
        offset,
        limit: 40,
      });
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
    this.selected = this.selected.includes(id)
      ? this.selected.filter((x) => x !== id)
      : [...this.selected, id];
  }
  inherited(id: string) {
    return this.selected.some((parent) => id.startsWith(parent + "/"));
  }
  async start(options: PackExecuteOptions) {
    if (!this.plan || this.running) return;
    const id = this.plan.id;
    this.running = true;
    this.error = "";
    this.starting = invoke<PackProgress>("pack_execute", { id, options });
    this.worker = this.follow(id, this.starting);
    await this.worker;
  }
  private async follow(id: string, starting: Promise<PackProgress>) {
    try {
      this.view = await starting;
      while (!terminal(this.view)) {
        await delay(300);
        try {
          this.accept(await invoke<PackProgress>("pack_snapshot", { id }));
        } catch (e) {
          this.error = formatError(e);
          await delay(800);
        }
      }
      if (this.view.outcome) {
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
    ++this.generation;
    ++this.pageGeneration;
    this.estimateKey = "";
    if (this.estimateTimer) clearTimeout(this.estimateTimer);
    this.estimateValue = { files: 0, bytes: 0 };
    await this.cancel();
    const old = this.plan;
    this.plan = null;
    this.view = null;
    this.selected = [];
    this.error = "";
    this.responding = false;
    this.inspecting = false;
    this.page = { entries: [], total: 0 };
    this.parent = "";
    this.offset = 0;
    if (old) await invoke("pack_release", { id: old.id });
  }
}
