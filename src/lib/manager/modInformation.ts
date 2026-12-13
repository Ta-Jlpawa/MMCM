import type { LibraryFile, InstanceFile } from "../generated/Library";
import type { ModInformation, FileOnlineInfo } from "../generated/Online";

import { format } from "../i18n";
export const compareNames = (a: string, b: string) => format().compare(a, b);
export const compareVersions = new Intl.Collator().compare;

// 正常展示使用后端已保存信息；首次批量请求返回前以已保存的本地声明占位。
export function modInformation(
  file: LibraryFile | InstanceFile,
  information?: FileOnlineInfo | null,
): ModInformation {
  if (information?.display) return information.display;
  const top = file.mods.filter((m) => !m.nestedPath);
  return {
    name: top[0]?.name || file.name,
    version: [...new Set(top.map((m) => m.version).filter(Boolean))].join(
      " / ",
    ),
    minecraft: [
      ...new Set(
        top.flatMap((m) =>
          m.dependencies
            .filter(
              (d) =>
                d.id === "minecraft" &&
                ["required", "depends"].includes(d.kind),
            )
            .map((d) => d.constraint),
        ),
      ),
    ],
    loaders: [...new Set(top.map((m) => m.loader))],
    description: [
      ...new Set(top.map((m) => m.description).filter(Boolean)),
    ].join("\n"),
  };
}
