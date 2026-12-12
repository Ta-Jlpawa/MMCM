import { tick } from "svelte";

type Operation = {
  label: string;
  page: () => string[];
  apply: (ids: string[]) => void;
  single?: boolean;
};

export class Selection {
  operation = $state.raw<Operation | null>(null);
  ids = $state.raw<string[]>([]);
  selected = $derived(new Set(this.ids));
  private origin: HTMLElement | null = null;

  start(operation: Operation) {
    this.origin = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    this.ids = [];
    this.operation = operation;
  }

  toggle(id: string) {
    if (this.operation?.single) this.ids = [id];
    else this.ids = this.selected.has(id)
      ? this.ids.filter(value => value !== id)
      : [...this.ids, id];
  }

  toggleGroup(ids: string[]) {
    const group = new Set(ids);
    this.ids = ids.every(id => this.selected.has(id))
      ? this.ids.filter(id => !group.has(id))
      : [...new Set([...this.ids, ...ids])];
  }

  cancel(restoreFocus = true) {
    const origin = this.origin;
    this.operation = null;
    this.ids = [];
    this.origin = null;
    if (restoreFocus && origin) void tick().then(() => {
      if (!this.operation && !document.querySelector("dialog:modal"))
        origin.focus({ preventScroll: true });
    });
  }

  confirm() {
    const { operation, ids } = this;
    if (!operation || !ids.length || (operation.single && ids.length !== 1)) return;
    // 在打开后续预览或对话框之前结束选择，交给操作独立的文件清单。
    this.cancel();
    operation.apply(ids);
  }
}
