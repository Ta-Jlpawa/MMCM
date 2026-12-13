import { tr } from "../i18n";
import type { ModGroup } from "../generated/Library";

export const emptyGroup = (): ModGroup => ({
  id: "",
  name: "",
  note: tr("common.aCollectionOfMods"),
  loader: "unknown",
  minecraftVersion: "",
  entries: [],
});
export class GroupEditor {
  draft = $state<ModGroup>(emptyGroup());
  sort = $state("name");
  open(group?: ModGroup) {
    this.draft = group
      ? JSON.parse(JSON.stringify(group))
      : { ...emptyGroup(), name: tr("common.newModGroup") };
  }
  reconcile(groups: ModGroup[], saved = false) {
    if (!this.draft.id) return true;
    const current = groups.find((g) => g.id === this.draft.id);
    if (!current) {
      this.open();
      return false;
    }
    if (saved) this.open(current);
    return true;
  }
}
