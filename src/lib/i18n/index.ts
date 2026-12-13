import { notify } from "../components/toasts";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { fromStore, writable } from "svelte/store";
import { formatters } from "./format";
import type { Args, Catalog, Dictionary, TranslationKey } from "./types";
import base from "./locales/zh-CN.json";

function flatten(doc: Record<string, object>): Dictionary {
  return Object.fromEntries(Object.entries(doc).flatMap(([ns, group]) =>
    Object.entries(group).map(([key, value]) => [ns + "." + key, value])));
}
const fallback = flatten(base);
const cache = new Map<string, Dictionary>();
export const languageChoice = writable("system");
export const languages = writable<Record<string, string>>({ "zh-CN": base._meta.name });
export const changingLanguage = writable(false);
const active = writable({ language: "zh-CN", messages: fallback, format: formatters("zh-CN") });
const state = fromStore(active);
export const format = () => state.current.format;

export function translate(key: string, args: Args = {}): string {
  const { messages, format } = state.current;
  const value = messages[key] ?? fallback[key] ?? key;
  const text = typeof value === "string" ? value : value[format.plural.select(Number(args.count))] ?? value.other;
  return text.replace(/\{(\w+)\}/g, (token, name) => {
    if (!Object.hasOwn(args, name)) return token;
    const v = args[name];
    return typeof v === "number" && name !== "version" ? format.number.format(v) : String(v ?? "");
  });
}

export function tr(key: TranslationKey, args?: Args) {
  return translate(key, args);
}

let system = "zh-CN";
async function apply(choice: string) {
  const language = choice === "system" ? system : choice;
  let messages = cache.get(language);
  if (!messages) {
    messages = isTauri()
      ? await invoke<Dictionary>("language_resource", { language })
      : fallback;
    cache.set(language, messages);
  }
  document.documentElement.lang = language;
  active.set({ language, messages, format: formatters(language) });
  languageChoice.set(choice);
}

export async function initializeLanguage() {
  if (!isTauri()) {
    const english = (await import("./locales/en-US.json")).default;
    languages.set({ "zh-CN": base._meta.name, "en-US": english._meta.name });
    cache.set("en-US", flatten(english));
    system = navigator.language.startsWith("en") ? "en-US" : "zh-CN";
    await apply(localStorage.getItem("mmcm.language") || "system");
    return [];
  }
  const catalog = await invoke<Catalog>("language_catalog");
  languages.set(catalog.names);
  system = catalog.system;
  await apply(catalog.choice);
  return catalog.warnings;
}

export async function setLanguage(choice: string) {
  changingLanguage.set(true);
  try {
    await apply(choice);
    if (isTauri()) await invoke("language_save", { language: choice });
    else localStorage.setItem("mmcm.language", choice);
    return true;
  } catch {
    notify(() => tr("settings.savedFailed"), "warning");
    return false;
  } finally {
    changingLanguage.set(false);
  }
}
