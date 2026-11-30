import type { ModGroup } from "../generated/Library";

export const emptyGroup = (): ModGroup => ({
  id: "",
  name: "",
  note: "一组模组",
  loader: "unknown",
  minecraftVersion: "",
  entries: [],
});
export class GroupEditor {
  draft = $state<ModGroup>(emptyGroup());
  selected = $state<string[]>([]);
  sort = $state("name");
  open(group?: ModGroup) {
    this.draft = group
      ? JSON.parse(JSON.stringify(group))
      : { ...emptyGroup(), name: "新 Mod 组" };
    this.selected = [];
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
