import { writable } from "svelte/store";

export type ToastText = string | (() => string);
export type ToastTone = "success" | "info" | "warning" | "error";
export const toasts = writable<{ id: number; text: ToastText; tone: ToastTone }[]>(
  [],
);
let serial = 0;
const timers = new Map<number, ReturnType<typeof setTimeout>>();
export function dismissToast(id: number) {
  clearTimeout(timers.get(id));
  timers.delete(id);
  toasts.update((items) => items.filter((item) => item.id !== id));
}
export function notify(text: ToastText, tone: ToastTone = "success") {
  const id = ++serial;
  const initial = typeof text === "function" ? text() : text;
  toasts.update(items => {
    const next = items.filter(item => (typeof item.text === "function" ? item.text() : item.text) !== initial || item.tone !== tone).slice(-2);
    for (const item of items) {
      if (next.includes(item)) continue;
      clearTimeout(timers.get(item.id));
      timers.delete(item.id);
    }
    return [...next, { id, text, tone }];
  });
  timers.set(
    id,
    setTimeout(() => dismissToast(id), initial.length > 80 || initial.includes("\n") ? 15000 : 5000),
  );
  return id;
}
