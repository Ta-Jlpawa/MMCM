import { writable } from "svelte/store";

export type ToastTone = "success" | "info" | "warning" | "error";
export const toasts = writable<{ id: number; text: string; tone: ToastTone }[]>(
  [],
);
let serial = 0;
const timers = new Map<number, ReturnType<typeof setTimeout>>();
export function dismissToast(id: number) {
  clearTimeout(timers.get(id));
  timers.delete(id);
  toasts.update((items) => items.filter((item) => item.id !== id));
}
export function notify(text: string, tone: ToastTone = "success") {
  const id = ++serial;
  toasts.update((items) => [...items, { id, text, tone }]);
  timers.set(
    id,
    setTimeout(() => dismissToast(id), 5000),
  );
  return id;
}
