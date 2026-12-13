import { tr } from "../i18n";
import type {
  LibraryIntent,
  LibraryOutcome,
  LibraryPreview,
} from "../generated/Library";

export class FileOperations {
  preview = $state<LibraryPreview | null>(null);
  intent = $state<LibraryIntent | null>(null);
  open = $state(false);
  force = $state(false);
  constructor(
    private api: {
      preview: (intent: LibraryIntent) => Promise<LibraryPreview>;
      execute: (id: string, force: boolean) => Promise<LibraryOutcome>;
    },
  ) {}
  async stage(intent: LibraryIntent) {
    const preview = await this.api.preview(intent);
    this.preview = preview;
    this.intent = intent;
    this.force = false;
    return preview;
  }
  async prepare(
    intent: LibraryIntent,
  ): Promise<"unchanged" | "commit" | "confirm"> {
    const preview = await this.stage(intent);
    const importing =
      intent.kind === "import" ||
      (intent.kind === "instanceAction" && intent.action === "import");
    const clear =
      !preview.requiresConfirmation &&
      !preview.blockers.length &&
      !preview.compatibility.length;
    if (preview.noChange && !preview.excluded.length && clear)
      return "unchanged";
    if ((intent.kind === "saveGroup" || importing) && clear) return "commit";
    return "confirm";
  }
  async commit() {
    if (!this.preview) throw Error(tr("common.previewExpiredGenerateANewPreview"));
    const result = await this.api.execute(this.preview.id, this.force);
    const skipped = this.preview.skippedItems.map((item) => item.message);
    this.open = false;
    this.preview = null;
    return { result, skipped, intent: this.intent };
  }
  clear() {
    this.preview = null;
    this.open = false;
  }
}
