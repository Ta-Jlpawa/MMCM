import { tr } from "../i18n";
import { fromStore } from "svelte/store";
import {
  onlineRevision,
  fileInformation,
  loadOnlineInformation,
} from "./online";
import { compareNames, compareVersions, modInformation } from "./modInformation";
import { manager } from "./api";
import { formatError } from "./errors";
import type {
  LibraryCatalog,
  LibraryFile,
  InstanceFile,
} from "../generated/Library";
import type { ModDeclaration } from "../generated/Instances";
export const loaderNames: Record<string, string> = {
  get vanilla() { return tr("common.vanilla"); },
  fabric: "Fabric",
  forge: "Forge",
  neoForge: "NeoForge",
  get unknown() { return tr("common.unknown"); },
};
export function createLibraryBrowser(getData: () => LibraryCatalog) {
  const information = fromStore(fileInformation),
    revision = fromStore(onlineRevision);
  const libraryFiles = $derived(getData().files);
  let tagDraft = $state<Record<string, string>>({});
  let detail = $state<LibraryFile | null>(null);
  let search = $state(""),
    loaderFilter = $state(""),
    mcFilter = $state<string | null>(null),
    statusFilter = $state(""),
    sort = $state("name");
  let mcMatches = $state(new Set<string>()),
    mcMatchedVersion = $state<string | null>(null),
    mcFilterError = $state("");
  $effect(() => {
    const version = mcFilter;
    libraryFiles;
    revision.current;
    let current = true;
    mcMatchedVersion = null;
    mcFilterError = "";
    if (version)
      void manager
        .minecraftMatches(version)
        .then((ids) => {
          if (current) {
            mcMatches = new Set(ids);
            mcMatchedVersion = version;
          }
        })
        .catch((e) => {
          if (current) mcFilterError = formatError(e);
        });
    return () => {
      current = false;
    };
  });
  let view = $state("identity"),
    page = $state(0),
    expanded = $state<string[]>([]);
  const fileById = $derived(new Map(libraryFiles.map((file) => [file.id, file])));
  const namesById = $derived(new Map(libraryFiles.flatMap((file) => file.mods).map((m) => [m.id, m.name])));
  const declarationIds = new WeakMap<ModDeclaration[], string[]>();
  const displays = new WeakMap<LibraryFile | InstanceFile, { info: unknown; value: ReturnType<typeof modInformation> }>();
  function ids(mods: ModDeclaration[]) {
    let value = declarationIds.get(mods);
    if (!value) { value = [...new Set(mods.filter((m) => !m.nestedPath).map((m) => m.id))]; declarationIds.set(mods, value); }
    return value;
  }
  function displayed(f: LibraryFile | InstanceFile) {
    const info = information.current[f.sha256], old = displays.get(f);
    if (old && old.info === info) return old.value;
    const value = modInformation(f, info);
    displays.set(f, { info, value });
    return value;
  }
  function label(f: LibraryFile | InstanceFile) {
    return displayed(f).name || f.name;
  }
  function versions(f: LibraryFile | InstanceFile) {
    return displayed(f).version || tr("common.unknownVersion");
  }
  function mc(f: LibraryFile | InstanceFile) {
    return displayed(f).minecraft.join(" / ") || tr("common.notSpecified");
  }
  function loaderText(f: LibraryFile | InstanceFile) {
    return (
      displayed(f)
        .loaders.map((l) => loaderNames[l])
        .join(" / ") || tr("common.unknown")
    );
  }
  function identities(f: LibraryFile) {
    const known = ids(f.mods);
    return known.length ? known : [tr("common.unknownLabel", { id: f.name, version: f.id.slice(0, 8) })];
  }
  function libraryFile(id: string) {
    return fileById.get(id);
  }
  $effect(() => {
    revision.current;
    for (const file of libraryFiles) loadOnlineInformation(file.sha256);
  });
  function makeModel(file: LibraryFile) {
    return { file, display: displayed(file), name: label(file), version: displayed(file).version,
      search: `${label(file)} ${file.name} ${ids(file.mods).join(" ")} ${ids(file.mods).flatMap((id) => getData().tags[id] || []).join(" ")}`.toLowerCase() };
  }
  const modelCache = new Map<string, { info: unknown; tags: LibraryCatalog["tags"]; value: ReturnType<typeof makeModel> }>();
  let modelBuilds = 0;
  let savedModels: ReturnType<typeof makeModel>[] = [];
  let savedFiles: LibraryFile[] | null = null, savedTags: LibraryCatalog["tags"] | null = null, savedInformation: unknown;
  const models = $derived.by(() => {
    const data = getData(), info = information.current;
    if (savedFiles === libraryFiles && savedTags === data.tags && savedInformation === info) return savedModels;
    savedFiles = libraryFiles; savedTags = data.tags; savedInformation = info;
    const current = new Set(libraryFiles.map((file) => file.id));
    for (const id of modelCache.keys()) if (!current.has(id)) modelCache.delete(id);
    savedModels = libraryFiles.map((file) => {
      const old = modelCache.get(file.id), info = information.current[file.sha256];
      if (old && old.value.file === file && old.tags === data.tags && old.info === info) return old.value;
      const value = makeModel(file); modelBuilds++;
      modelCache.set(file.id, { info, tags: data.tags, value }); return value;
    });
    return savedModels;
  });
  const normalizedSearch = $derived(search.toLowerCase());
  const matching = $derived(models.filter((m) =>
    (!normalizedSearch || m.search.includes(normalizedSearch)) &&
    (!loaderFilter || m.display.loaders.includes(loaderFilter as typeof m.display.loaders[number])) &&
    (!mcFilter || (mcMatchedVersion === mcFilter && mcMatches.has(m.file.id))) &&
    (!statusFilter || (statusFilter === "missing" ? m.file.missing : statusFilter === "unknown" ? ids(m.file.mods).length === 0 : !m.file.missing && m.file.issues.length === 0))
  ).sort((a,b) => sort === "version" ? compareVersions(a.version, b.version) : compareNames(a.name, b.name)).map((m) => m.file));
  const filesByIdentity = $derived.by(() => {
    const groups = new Map<string, LibraryFile[]>();
    for (const file of matching) for (const identity of identities(file)) {
      const group = groups.get(identity);
      if (group) group.push(file); else groups.set(identity, [file]);
    }
    return groups;
  });
  const aggregates = $derived([...filesByIdentity.keys()]);
  const identityFiles = (key: string) => filesByIdentity.get(key) || [];
  const pageFiles = $derived(matching.slice(page * 100, page * 100 + 100));
  const pageIdentities = $derived(aggregates.slice(page * 50, page * 50 + 50));
  function dependencyNames(f: LibraryFile | InstanceFile) {
    const declared = f.mods
      .filter((m) => !m.nestedPath)
      .flatMap((m) =>
        m.dependencies
          .filter(
            (d) =>
              ["required", "depends"].includes(d.kind) &&
              ![
                "minecraft",
                "fabricloader",
                "forge",
                "neoforge",
                "java",
              ].includes(d.id),
          )
          .map((d) => d.id),
      );
    return [...new Set(declared)].map((id) => namesById.get(id) || id);
  }

  return {
    diagnostics: () => ({ modelBuilds }),
    get tagDraft() {
      return tagDraft;
    },
    set tagDraft(value: typeof tagDraft) {
      tagDraft = value;
    },
    get detail() {
      return detail;
    },
    set detail(value: typeof detail) {
      detail = value;
    },
    get search() {
      return search;
    },
    set search(value: typeof search) {
      search = value;
    },
    get loaderFilter() {
      return loaderFilter;
    },
    set loaderFilter(value: typeof loaderFilter) {
      loaderFilter = value;
    },
    get mcFilter() {
      return mcFilter;
    },
    set mcFilter(value: typeof mcFilter) {
      mcFilter = value;
    },
    get statusFilter() {
      return statusFilter;
    },
    set statusFilter(value: typeof statusFilter) {
      statusFilter = value;
    },
    get sort() {
      return sort;
    },
    set sort(value: typeof sort) {
      sort = value;
    },
    get mcMatches() {
      return mcMatches;
    },
    get mcMatchedVersion() {
      return mcMatchedVersion;
    },
    get mcFilterError() {
      return mcFilterError;
    },
    get view() {
      return view;
    },
    set view(value: typeof view) {
      view = value;
    },
    get page() {
      return page;
    },
    set page(value: typeof page) {
      page = value;
    },
    get expanded() {
      return expanded;
    },
    set expanded(value: typeof expanded) {
      expanded = value;
    },
    get matching() {
      return matching;
    },
    get aggregates() {
      return aggregates;
    },
    get pageFiles() {
      return pageFiles;
    },
    get pageIdentities() {
      return pageIdentities;
    },
    ids,
    displayed,
    label,
    versions,
    mc,
    loaderText,
    identities,
    identityFiles,
    libraryFile,
    dependencyNames,
  };
}
