import type { LoaderKind } from "../generated/Instances";
import type { DropdownOption } from "../components/dropdown";

const supportedLoaders: DropdownOption<LoaderKind>[] = [
  { value: "fabric", label: "Fabric" },
  { value: "forge", label: "Forge" },
  { value: "neoForge", label: "NeoForge" },
];
export const groupLoaders: DropdownOption<LoaderKind>[] = [
  { value: "unknown", label: "请选择加载器", disabled: true },
  ...supportedLoaders,
];
export const instanceLoaders: DropdownOption<LoaderKind>[] = [
  { value: "vanilla", label: "原版", disabled: true },
  ...supportedLoaders,
  { value: "unknown", label: "未知" },
];
export const filterLoaders = [
  { value: "", label: "全部" },
  ...supportedLoaders,
];
export const modSortOptions = [
  { value: "name", label: "名称" },
  { value: "version", label: "版本文本" },
];
