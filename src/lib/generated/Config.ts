// 此文件由 pnpm bindings 生成，请勿手动修改。

export type ConfigFormat = "toml" | "json" | "text";

export type ConfigValueKind = "string" | "boolean" | "integer" | "float" | "null" | "array" | "object" | "datetime";

export type ConfigValue = { kind: ConfigValueKind, raw: string, };

export type ConfigEntry = { path: Array<string>, value: ConfigValue, editable: boolean, };

export type ConfigReadOnlyReason = "unsupportedFormat" | "unsupportedEncoding" | "invalidSyntax" | "duplicateKey" | "unsupportedStructure" | "resourceLimit";

export type ConfigInspection = { format: ConfigFormat, sourceSha256: string, text: string | null, entries: Array<ConfigEntry>, readOnlyReason: ConfigReadOnlyReason | null, };

export type ConfigEdit = { path: Array<string>, replacement: string, };

export type ConfigKeyChange = { path: Array<string>, before: ConfigValue, after: ConfigValue, };

export type ConfigDifferenceKind = "added" | "removed" | "valueChanged" | "typeChanged";

export type ConfigDifference = { path: Array<string>, kind: ConfigDifferenceKind, before: ConfigValue | null, after: ConfigValue | null, };

export type ConfigPatchPreview = { sourceSha256: string, candidateSha256: string, candidateText: string, changes: Array<ConfigKeyChange>, };
