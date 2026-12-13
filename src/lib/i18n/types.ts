import type base from "./locales/zh-CN.json";

type Namespace = Exclude<keyof typeof base, "_meta">;
export type TranslationKey = {
  [K in Namespace]: `${K}.${keyof (typeof base)[K] & string}`
}[Namespace];
export type Args = Record<string, unknown>;
export type Dictionary = Record<string, string | Record<string, string>>;
export type Catalog = { names: Record<string, string>; system: string; choice: string; warnings: string[] };
