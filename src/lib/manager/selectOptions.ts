import { tr } from "../i18n";
import type { LoaderKind } from "../generated/Instances";
import type { DropdownOption } from "../components/dropdown";

const supportedLoaders: DropdownOption<LoaderKind>[] = [
  { value: "fabric", label: "Fabric" },
  { value: "forge", label: "Forge" },
  { value: "neoForge", label: "NeoForge" },
];
export const groupLoaders: DropdownOption<LoaderKind>[] = [
  { value: "unknown", get label() { return tr("common.chooseLoader"); }, disabled: true },
  ...supportedLoaders,
];
export const instanceLoaders: DropdownOption<LoaderKind>[] = [
  { value: "vanilla", get label() { return tr("common.vanilla"); }, disabled: true },
  ...supportedLoaders,
  { value: "unknown", get label() { return tr("common.unknown"); } },
];
export const filterLoaders = [
  { value: "", get label() { return tr("common.all"); } },
  ...supportedLoaders,
];
export const modSortOptions = [
  { value: "name", get label() { return tr("common.name"); } },
  { value: "version", get label() { return tr("common.versionText"); } },
];
