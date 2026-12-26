use super::{
    archive::{DirectorySnapshot, ExportSource, OutputSnapshot},
    files,
    planning::{ExportFile, export_plan},
};
use crate::{
    adapters::modpack::{self, Result, error},
    application::library::{LibraryService, online::OnlineService},
    domain::*,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::AtomicBool},
};

#[derive(Clone)]
struct Node {
    entry: PackEntry,
    source: PathBuf,
    saved_hash: Option<String>,
}
#[derive(Clone)]
pub struct ExportTree {
    library: LibraryService,
    source: PackInspectRequest,
    registration: serde_json::Value,
    nodes: BTreeMap<String, Node>,
    statistics: BTreeMap<String, PackEstimate>,
    children: BTreeMap<String, Vec<String>>,
    pub data_root: Option<PathBuf>,
    mods_root: Option<PathBuf>,
    alternate_root: Option<PathBuf>,
    pub environment: EnvironmentSpec,
    pub name: String,
    pub shared: bool,
    guards: Vec<(PathBuf, String)>,
}

impl ExportTree {
    pub fn inspect(library: &LibraryService, request: &PackInspectRequest) -> Result<Self> {
        let catalog = library.catalog_snapshot()?;
        let mut tree = Self {
            library: library.clone(),
            source: request.clone(),
            registration: registration(library, request)?,
            nodes: BTreeMap::new(),
            statistics: BTreeMap::new(),
            children: BTreeMap::new(),
            data_root: None,
            mods_root: None,
            alternate_root: None,
            environment: EnvironmentSpec {
                minecraft: String::new(),
                loader: LoaderKind::Unknown,
                loader_version: String::new(),
            },
            name: String::new(),
            shared: false,
            guards: vec![],
        };
        match request {
            PackInspectRequest::Instance { instance_id } => {
                let i = catalog
                    .instances
                    .iter()
                    .find(|i| i.id == *instance_id)
                    .ok_or_else(|| error("notFound", ui_text!("errors.instanceNoLongerManaged")))?;
                let game = catalog
                    .game_roots
                    .iter()
                    .find(|r| r.instance_ids.contains(instance_id));
                let shared = game.filter(|r| !r.isolated);
                tree.alternate_root = game.map(|r| {
                    PathBuf::from(if r.isolated {
                        &r.directory
                    } else {
                        &i.directory
                    })
                });
                let root = PathBuf::from(shared.map_or(i.directory.as_str(), |r| &r.directory));
                tree.shared = shared.is_some();
                tree.remember(&root)?;
                tree.data_root = Some(root);
                tree.mods_root = Some(PathBuf::from(&i.mods_directory));
                tree.name = i.name.clone();
                tree.environment = EnvironmentSpec {
                    minecraft: i.environment.minecraft_version.clone().unwrap_or_default(),
                    loader: i.environment.loader,
                    loader_version: i.environment.loader_version.clone().unwrap_or_default(),
                };
                let cancel = AtomicBool::new(false);
                tree.load("", &cancel)?;
                tree.add_legacy_disabled(&Path::new(&i.directory).join(".mmcm-disabled"))?;
                if tree.nodes.contains_key("mods") {
                    tree.load("mods", &cancel)?;
                }
            }
            PackInspectRequest::Group { group_id } => {
                let group = catalog
                    .groups
                    .iter()
                    .find(|g| g.id == *group_id)
                    .ok_or_else(|| error("notFound", ui_text!("errors.modGroupRemoved")))?;
                tree.name = group.name.clone();
                let library_path = PathBuf::from(library.library_directory()?);
                if library_path.try_exists()? {
                    tree.remember(&library_path)?;
                }
                tree.data_root = Some(library_path);
                tree.environment.minecraft = group.minecraft_version.clone().unwrap_or_default();
                tree.environment.loader = group.loader;
                let mut ids = vec![];
                for entry in &group.entries {
                    let file = catalog
                        .files
                        .iter()
                        .find(|f| f.id == entry.file_id && !f.missing)
                        .ok_or_else(|| {
                            error(
                                "sourceUnavailable",
                                ui_text!("errors.repairMissingGroupFilesFirst"),
                            )
                        })?;
                    let source = library.resolve_library_file(&catalog, &file.id)?;
                    if tree.nodes.contains_key(&file.id) {
                        return Err(error(
                            "packCollision",
                            ui_text!("errors.duplicateGroupFileReference"),
                        ));
                    }
                    let base = file.name.strip_suffix(".disabled").unwrap_or(&file.name);
                    let filename = if entry.enabled {
                        base.to_owned()
                    } else {
                        format!("{base}.disabled")
                    };
                    let path = modpack::content_path(&format!("mods/{filename}"))?;
                    let node = Node {
                        entry: PackEntry {
                            id: file.id.clone(),
                            path,
                            category: ui_text!("backend.mods").into(),
                            directory: false,
                            selected: entry.enabled,
                            bytes: files::open(&source)?.metadata()?.len(),
                            required: false,
                            enabled: entry.enabled,
                        },
                        source,
                        saved_hash: Some(file.sha256.clone()),
                    };
                    ids.push(node.entry.id.clone());
                    tree.nodes.insert(node.entry.id.clone(), node);
                }
                tree.children.insert(String::new(), ids);
            }
            _ => {
                return Err(error(
                    "invalidState",
                    ui_text!("errors.invalidExportSource"),
                ));
            }
        }
        Ok(tree)
    }
    fn add_legacy_disabled(&mut self, directory: &Path) -> Result<()> {
        if !directory.try_exists()? {
            return Ok(());
        }
        self.remember(directory)?;
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| error("packPath", ui_text!("errors.invalidDisabledModName")))?;
            let base = name.strip_suffix(".disabled").unwrap_or(&name);
            if !base.to_ascii_lowercase().ends_with(".jar") {
                continue;
            }
            let id = format!("legacy:{name}");
            let path = modpack::content_path(&format!("mods/{base}.disabled"))?;
            let node = Node {
                entry: PackEntry {
                    id: id.clone(),
                    path,
                    category: ui_text!("backend.mods").into(),
                    directory: false,
                    selected: false,
                    bytes: files::open(&entry.path())?.metadata()?.len(),
                    required: false,
                    enabled: false,
                },
                source: entry.path(),
                saved_hash: None,
            };
            self.nodes.insert(id.clone(), node);
            self.children.entry(String::new()).or_default().push(id);
        }
        Ok(())
    }
    fn remember(&mut self, path: &Path) -> Result<()> {
        let guard = crate::storage::platform::directory_guard(path)?;
        self.guards
            .push((path.to_owned(), crate::storage::platform::identity(&guard)?));
        Ok(())
    }
    fn load(&mut self, parent: &str, cancel: &AtomicBool) -> Result<()> {
        files::cancelled(cancel)?;
        if self.children.contains_key(parent) {
            return Ok(());
        }
        let directory = if parent.is_empty() {
            self.data_root
                .clone()
                .ok_or_else(|| error("invalidEntry", ui_text!("errors.noInstanceFolder")))?
        } else {
            self.nodes
                .get(parent)
                .filter(|n| n.entry.directory)
                .ok_or_else(|| error("invalidEntry", ui_text!("errors.folderEntryNotFound")))?
                .source
                .clone()
        };
        let _guard = crate::storage::platform::directory_guard(&directory)?;
        let mut candidates = Vec::new();
        for entry in fs::read_dir(&directory)? {
            files::cancelled(cancel)?;
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| error("packPath", ui_text!("errors.invalidFileNameInFolder")))?;
            if parent.is_empty() && name.eq_ignore_ascii_case("mods") {
                continue;
            }
            let path = if parent.is_empty() {
                name
            } else {
                format!("{parent}/{name}")
            };
            if selectable(&path) {
                candidates.push((path, entry.path()));
            }
        }
        if parent.is_empty()
            && let Some(mods) = &self.mods_root
            && mods.try_exists()?
        {
            candidates.push(("mods".into(), mods.clone()));
        }
        // 有些启动器只隔离模组。优先使用实际游戏目录，仅补充另一登记目录的可选文件。
        let mut fallback = BTreeSet::new();
        if parent.is_empty()
            && let Some(other) = self.alternate_root.clone()
            && other != directory
            && other.try_exists()?
        {
            for name in PERSONAL_FILES {
                if candidates
                    .iter()
                    .any(|(path, _)| path.eq_ignore_ascii_case(name))
                {
                    continue;
                }
                let path = other.join(name);
                if path.is_file() {
                    if fallback.is_empty() {
                        self.remember(&other)?;
                    }
                    fallback.insert(name);
                    candidates.push((name.into(), path));
                }
            }
        }
        candidates.sort_by_cached_key(|a| a.0.to_lowercase());
        let mut ids = vec![];
        for (path, source) in candidates {
            files::cancelled(cancel)?;
            modpack::content_path(&path)?;
            let m = fs::symlink_metadata(&source)?;
            if m.file_type().is_symlink() {
                return Err(error(
                    "packPath",
                    format!(ui_text!("errors.linkFound"), path = path),
                ));
            }
            if m.is_dir() {
                crate::storage::platform::directory_guard(&source)?;
            } else {
                files::open(&source)?;
            }
            let is_mod = mod_file(&path);
            let enabled = !disabled(&path);
            let selected = matches!(
                path.to_ascii_lowercase().as_str(),
                "config"
                    | "defaultconfigs"
                    | "scripts"
                    | "kubejs"
                    | "global_packs"
                    | "globalpacks"
                    | "global_data_packs"
                    | "moonlight-global-datapacks"
                    | "tacz"
            ) || is_mod && enabled;
            let id = if fallback.contains(path.as_str()) {
                format!("fallback:{path}")
            } else {
                path.clone()
            };
            let node = Node {
                entry: PackEntry {
                    id: id.clone(),
                    path: path.clone(),
                    category: category(&path).into(),
                    directory: m.is_dir(),
                    selected,
                    bytes: if m.is_file() { m.len() } else { 0 },
                    required: false,
                    enabled,
                },
                source,
                saved_hash: None,
            };
            ids.push(id.clone());
            self.nodes.insert(id, node);
        }
        if self.nodes.len() > modpack::MAX_ENTRIES {
            return Err(error(
                "packBudget",
                ui_text!("errors.tooManyFileTreeEntries"),
            ));
        }
        self.children.insert(parent.into(), ids);
        Ok(())
    }
    pub(super) fn page(
        &mut self,
        parent: &str,
        offset: usize,
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<PackEntryPage> {
        self.load(parent, cancel)?;
        let ids = &self.children[parent];
        Ok(PackEntryPage {
            entries: ids
                .iter()
                .skip(offset)
                .take(limit.clamp(1, 200))
                .map(|id| self.nodes[id].entry.clone())
                .collect(),
            total: ids.len() as u32,
        })
    }
    pub(super) fn estimate(
        tree: &Mutex<Self>,
        ids: &[String],
        cancel: &AtomicBool,
    ) -> Result<PackEstimate> {
        // 仅在复制选中项时持锁，递归统计不阻塞目录翻页或其他计划。
        let selected = {
            let tree = tree.lock().unwrap();
            files::cancelled(cancel)?;
            ids.iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|id| {
                    tree.nodes.get(id).cloned().ok_or_else(|| {
                        error(
                            "invalidEntry",
                            ui_text!("errors.selectItemsFromTheCurrentScan"),
                        )
                    })
                })
                .collect::<Result<Vec<_>>>()?
        };
        let directories: BTreeSet<_> = selected
            .iter()
            .filter(|n| n.entry.directory)
            .map(|n| n.source.as_path())
            .collect();
        let mut result = PackEstimate::default();
        for node in &selected {
            files::cancelled(cancel)?;
            if !directories.is_empty()
                && node
                    .source
                    .ancestors()
                    .skip(1)
                    .any(|path| directories.contains(path))
            {
                continue;
            }
            let value = if node.entry.directory {
                let cached = tree.lock().unwrap().statistics.get(&node.entry.id).cloned();
                if let Some(value) = cached {
                    value
                } else {
                    let value =
                        DirectorySnapshot::estimate(&node.source, &node.entry.path, cancel)?;
                    tree.lock()
                        .unwrap()
                        .statistics
                        .insert(node.entry.id.clone(), value.clone());
                    value
                }
            } else {
                PackEstimate {
                    files: 1,
                    bytes: node.entry.bytes,
                }
            };
            result.files = result
                .files
                .checked_add(value.files)
                .ok_or_else(|| error("packBudget", ui_text!("errors.selectionCountOverflow")))?;
            result.bytes = result
                .bytes
                .checked_add(value.bytes)
                .ok_or_else(|| error("packBudget", ui_text!("errors.selectionSizeOverflow")))?;
        }
        if result.files as usize > modpack::MAX_ENTRIES || result.bytes > modpack::MAX_EXPANDED {
            return Err(error(
                "packBudget",
                ui_text!("errors.selectionExceedsLimit"),
            ));
        }
        Ok(result)
    }
    pub fn defaults(&self) -> Vec<String> {
        self.nodes
            .values()
            .filter(|n| n.entry.selected)
            .map(|n| n.entry.id.clone())
            .collect()
    }
    pub fn count(&self) -> (u32, u64) {
        self.nodes
            .values()
            .filter(|n| n.entry.selected)
            .fold((0, 0), |(count, bytes), n| {
                (count + 1, bytes + n.entry.bytes)
            })
    }

    pub(super) fn execute(
        &self,
        online: &OnlineService,
        options: &PackExecuteOptions,
        output: &OutputSnapshot,
        job: &super::session::Job,
        progress: &mut dyn FnMut(&str, u64, u64),
        review: &mut dyn FnMut(&PackDefinition) -> Result<()>,
    ) -> Result<PackOutcome> {
        let cancel = &job.cancel;
        self.validate_registration()?;
        let PackExecuteOptions::Export {
            format,
            metadata,
            environment,
            mode,
            selected_ids,
            overwrite,
            ..
        } = options
        else {
            return Err(error(
                "invalidState",
                ui_text!("errors.exportOptionsRequired"),
            ));
        };
        if !self.environment.minecraft.is_empty()
            && self.environment.minecraft != environment.minecraft
            || self.environment.loader.supports_mods()
                && self.environment.loader != environment.loader
            || !self.environment.loader_version.is_empty()
                && self.environment.loader_version != environment.loader_version
        {
            return Err(error(
                "stalePlan",
                ui_text!("errors.exportEnvironmentDiffersFromSource"),
            ));
        }
        let _guards = self
            .guards
            .iter()
            .map(|(path, id)| {
                let file = crate::storage::platform::directory_guard(path)?;
                if crate::storage::platform::identity(&file)? != *id {
                    return Err(error(
                        "sourceChanged",
                        ui_text!("errors.sourceFolderIdentityChanged"),
                    ));
                }
                Ok(file)
            })
            .collect::<Result<Vec<_>>>()?;
        for root in [self.data_root.as_ref(), self.mods_root.as_ref()]
            .into_iter()
            .flatten()
        {
            if root.try_exists()? && output.path.starts_with(fs::canonicalize(root)?) {
                return Err(error(
                    "packPath",
                    ui_text!("errors.outputCannotBeInsideSource"),
                ));
            }
        }
        let mut items = BTreeMap::new();
        let mut trees = vec![];
        for id in selected_ids.iter().collect::<BTreeSet<_>>() {
            let node = self.nodes.get(id).ok_or_else(|| {
                error(
                    "invalidEntry",
                    ui_text!("errors.selectItemsFromTheCurrentScan"),
                )
            })?;
            files::cancelled(cancel)?;
            if node.entry.directory {
                job.export_files(
                    ui_text!("progress.collectingExportFiles"),
                    0,
                    0,
                    Some(&node.entry.path),
                );
                let tree = DirectorySnapshot::enumerate(&node.source, &node.entry.path, cancel)?;
                for child in &tree.files {
                    let path = format!("{}/{child}", node.entry.path);
                    if selectable(&path) {
                        items.insert(path, (node.source.join(child), None));
                    }
                }
                trees.push(tree);
            } else {
                let data = (node.source.clone(), node.saved_hash.clone());
                if let Some(previous) = items.insert(node.entry.path.clone(), data.clone())
                    && previous != data
                {
                    return Err(error(
                        "packCollision",
                        format!(
                            ui_text!("errors.multipleSourcesShareExportPath"),
                            path = node.entry.path
                        ),
                    ));
                }
            }
        }
        if items.len() > modpack::MAX_ENTRIES {
            return Err(error("packBudget", ui_text!("errors.tooManySourceEntries")));
        }
        let items: Vec<_> = items.into_iter().collect();
        let total = items.len();
        let checked = check_files(
            &items,
            job,
            ui_text!("progress.checkingExportFiles"),
            |item| &item.0,
            |(path, (source, saved_hash))| {
                let mut input = files::open(source)?;
                let size = input.metadata()?.len();
                let (hashes, bytes) =
                    files::export_digest(&mut input, size, cancel, &mut |_, _| {})?;
                if saved_hash.is_some() && *saved_hash != hashes.sha256 {
                    return Err(error(
                        "sourceChanged",
                        format!(ui_text!("errors.groupFileChanged"), path = path),
                    ));
                }
                Ok((hashes, bytes))
            },
        )?;
        let mut records = Vec::with_capacity(total);
        let mut sources = BTreeMap::new();
        for ((path, (source, _)), (hashes, bytes)) in items.into_iter().zip(checked) {
            files::cancelled(cancel)?;
            let is_mod = mod_file(&path);
            let enabled = !disabled(&path);
            let path = if is_mod && path.starts_with("mods/disabled/") {
                format!(
                    "mods/{}.disabled",
                    path.rsplit('/')
                        .next()
                        .unwrap_or("")
                        .trim_end_matches(".disabled")
                )
            } else {
                path
            };
            let record = ExportFile {
                id: path.clone(),
                path: path.clone(),
                bytes,
                enabled,
                is_mod,
                hashes: hashes.clone(),
                redistribution: None,
                references: vec![],
            };
            if sources
                .insert(
                    path.clone(),
                    ExportSource {
                        path: source,
                        hashes,
                        bytes,
                    },
                )
                .is_some()
            {
                return Err(error(
                    "packCollision",
                    format!(ui_text!("errors.duplicateExportPath"), path = path),
                ));
            }
            records.push(record);
        }
        let lookup_failures = if *mode == PackModMode::Embedded {
            0
        } else {
            super::references::resolve(
                &online.export_context()?,
                *format,
                *mode,
                &mut records,
                &sources,
                job,
            )?
        };
        files::cancelled(cancel)?;
        let mut pack = export_plan(
            *format,
            metadata.clone(),
            environment.clone(),
            *mode,
            &records,
        )?;
        if lookup_failures > 0 {
            pack.warnings.push(format!(
                ui_text!("backend.lookupFailures"),
                count = lookup_failures
            ));
        }
        review(&pack)?;
        self.validate_registration()?;
        super::archive::export(
            &pack, &sources, &trees, output, *overwrite, cancel, progress,
        )?;
        Ok(PackOutcome {
            instance_id: None,
            output: Some(output.path.display().to_string()),
            java_path: None,
            skipped_mods: vec![],
            warnings: pack.warnings,
            residuals: vec![],
            scope: ChangeScope::default(),
        })
    }
    fn validate_registration(&self) -> Result<()> {
        if registration(&self.library, &self.source)? != self.registration {
            return Err(error(
                "stalePlan",
                ui_text!("errors.exportSourceRegistrationChangedSelectAgain"),
            ));
        }
        Ok(())
    }
}

// 只比较本次来源，其他实例和组的修改不使只读导出失效。
fn registration(
    library: &LibraryService,
    source: &PackInspectRequest,
) -> Result<serde_json::Value> {
    let catalog = library.catalog_snapshot()?;
    match source {
        PackInspectRequest::Group { group_id } => {
            let group = catalog
                .groups
                .iter()
                .find(|g| &g.id == group_id)
                .ok_or_else(|| error("notFound", ui_text!("errors.modGroupRemoved")))?;
            Ok(serde_json::json!([group, library.library_directory()?]))
        }
        PackInspectRequest::Instance { instance_id } => {
            let instance = catalog
                .instances
                .iter()
                .find(|i| &i.id == instance_id)
                .ok_or_else(|| error("notFound", ui_text!("errors.instanceNoLongerManaged")))?;
            let root = catalog
                .game_roots
                .iter()
                .find(|r| r.instance_ids.contains(instance_id))
                .map(|r| (&r.id, &r.directory, r.isolated));
            Ok(serde_json::json!([instance, root]))
        }
        _ => Err(error(
            "invalidState",
            ui_text!("errors.invalidExportSource"),
        )),
    }
}

const PERSONAL_FILES: [&str; 4] = [
    "servers.dat",
    "options.txt",
    "optionsof.txt",
    "optionsshaders.txt",
];

fn category(path: &str) -> &str {
    match path
        .split('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "mods" => ui_text!("backend.mods"),
        "saves" => ui_text!("backend.worlds"),
        "shaderpacks" => ui_text!("backend.shaders"),
        "resourcepacks" => ui_text!("backend.resourcePacks"),
        name if PERSONAL_FILES.contains(&name) => ui_text!("backend.personalData"),
        _ => ui_text!("backend.gameData"),
    }
}
fn mod_file(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.starts_with("mods/") && (path.ends_with(".jar") || path.ends_with(".jar.disabled"))
}
fn disabled(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".disabled") || path.starts_with("mods/disabled/")
}
pub(super) fn selectable(path: &str) -> bool {
    let lower = path.to_lowercase();
    let root = lower.split('/').next().unwrap_or("");
    modpack::allowed_content(path)
        && (PERSONAL_FILES.contains(&lower.as_str())
            || matches!(
                root,
                "mods"
                    | "config"
                    | "defaultconfigs"
                    | "scripts"
                    | "kubejs"
                    | "shaderpacks"
                    | "resourcepacks"
                    | "saves"
                    | "distant_horizons_server_data"
                    | "xaero"
                    | "xaerowaypoints"
                    | "xaeroworldmap"
                    | "datapacks"
                    | "global_packs"
                    | "globalpacks"
                    | "resources"
                    | "openloader"
                    | "paxi"
                    | "patchouli_books"
                    | "schematics"
                    | "global_data_packs"
                    | "moonlight-global-datapacks"
                    | "fancymenu_data"
                    | "tacz"
                    | "crafttweaker"
            ))
        && lower.split('/').all(|part| {
            !part.starts_with('.')
                && !matches!(
                    part,
                    "logs"
                        | "cache"
                        | "crash-reports"
                        | "accounts.json"
                        | "launcher_profiles.json"
                        | "session.lock"
                )
                && !part.ends_with(".tmp")
                && !part.ends_with(".part")
                && !part.ends_with(".log")
        })
}

// 只并行处理本地文件。进度和当前路径一起更新，返回顺序与输入一致。
pub(super) fn check_files<T: Sync, R: Send>(
    items: &[T],
    job: &super::session::Job,
    phase: &str,
    path: impl Fn(&T) -> &str + Sync,
    check: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(4);
    let status = Mutex::new((0usize, BTreeSet::new()));
    super::parallel::map(items, workers, &job.cancel, |item| {
        let path = path(item);
        {
            let mut state = status.lock().unwrap();
            state.1.insert(path.to_owned());
            job.export_files(phase, state.0, items.len(), Some(path));
        }
        let result = check(item)?;
        let mut state = status.lock().unwrap();
        state.0 += 1;
        state.1.remove(path);
        job.export_files(
            phase,
            state.0,
            items.len(),
            state.1.first().map(String::as_str),
        );
        Ok(result)
    })
}
