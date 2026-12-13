use super::{
    archive::{DirectorySnapshot, ExportSource, OutputSnapshot},
    files,
    planning::{ExactReference, ExportFile, export_plan},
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
    sync::atomic::AtomicBool,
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
                let shared = catalog
                    .game_roots
                    .iter()
                    .find(|r| !r.isolated && r.instance_ids.contains(instance_id));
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
                tree.load("")?;
                tree.add_legacy_disabled(&Path::new(&i.directory).join(".mmcm-disabled"))?;
                if tree.nodes.contains_key("mods") {
                    tree.load("mods")?;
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
    fn load(&mut self, parent: &str) -> Result<()> {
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
        candidates.sort_by_cached_key(|a| a.0.to_lowercase());
        let mut ids = vec![];
        for (path, source) in candidates {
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
                path.as_str(),
                "config" | "defaultconfigs" | "scripts" | "kubejs"
            ) || is_mod && enabled;
            let node = Node {
                entry: PackEntry {
                    id: path.clone(),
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
            ids.push(path.clone());
            self.nodes.insert(path, node);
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
    pub fn page(&mut self, parent: &str, offset: usize, limit: usize) -> Result<PackEntryPage> {
        self.load(parent)?;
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
    pub fn estimate(&mut self, ids: &[String]) -> Result<PackEstimate> {
        let selected = ids
            .iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|id| {
                self.nodes.get(id).cloned().ok_or_else(|| {
                    error(
                        "invalidEntry",
                        ui_text!("errors.selectItemsFromTheCurrentScan"),
                    )
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut result = PackEstimate::default();
        let cancel = AtomicBool::new(false);
        for node in &selected {
            if selected.iter().any(|parent| {
                parent.entry.directory
                    && parent.entry.id != node.entry.id
                    && node.source.starts_with(&parent.source)
            }) {
                continue;
            }
            if !self.statistics.contains_key(&node.entry.id) {
                let estimate = if node.entry.directory {
                    let tree =
                        DirectorySnapshot::selected(&node.source, &node.entry.path, &cancel)?;
                    let mut total = 0u64;
                    for path in &tree.files {
                        total = total
                            .checked_add(files::open(&node.source.join(path))?.metadata()?.len())
                            .ok_or_else(|| {
                                error("packBudget", ui_text!("errors.selectionSizeOverflow"))
                            })?;
                    }
                    PackEstimate {
                        files: tree.files.len() as u32,
                        bytes: total,
                    }
                } else {
                    PackEstimate {
                        files: 1,
                        bytes: node.entry.bytes,
                    }
                };
                self.statistics.insert(node.entry.id.clone(), estimate);
            }
            let value = &self.statistics[&node.entry.id];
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

    pub fn execute(
        &self,
        online: &OnlineService,
        options: &PackExecuteOptions,
        output: &OutputSnapshot,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str, u64, u64),
        review: &mut dyn FnMut(&PackDefinition) -> Result<()>,
    ) -> Result<PackOutcome> {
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
            if node.entry.directory {
                let tree = DirectorySnapshot::selected(&node.source, &node.entry.path, cancel)?;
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
        let information = online.export_context()?;
        let mut records = vec![];
        let mut sources = BTreeMap::new();
        let mut warnings = vec![];
        for (path, (source, saved_hash)) in items {
            files::cancelled(cancel)?;
            progress(
                ui_text!("progress.checkingExportFiles"),
                records.len() as u64,
                0,
            );
            let (hashes, bytes) = files::hashes(&source, cancel)?;
            if saved_hash.is_some() && saved_hash != hashes.sha256 {
                return Err(error(
                    "sourceChanged",
                    format!(ui_text!("errors.groupFileChanged"), path = path),
                ));
            }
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
            let mut record = ExportFile {
                id: path.clone(),
                path: path.clone(),
                bytes,
                enabled,
                is_mod,
                hashes: hashes.clone(),
                redistribution: information.distribution(&hashes, bytes),
                references: vec![],
            };
            if is_mod {
                let platform = match format {
                    PackFormat::Modrinth => ModPlatform::Modrinth,
                    PackFormat::Curseforge => ModPlatform::Curseforge,
                };
                let lookup = information.information(
                    hashes.sha256.as_deref().expect("已计算摘要"),
                    &source,
                    platform,
                    *mode != PackModMode::Embedded && enabled,
                    cancel,
                );
                match lookup {
                    Ok(Some(info)) => {
                        if let Some(version) = info.exact {
                            for file in &version.files {
                                let digest = file.digest();
                                let proof = match digest.algorithm {
                                    ChecksumAlgorithm::Sha1 => PackHashes {
                                        sha1: Some(digest.value),
                                        ..Default::default()
                                    },
                                    ChecksumAlgorithm::Sha512 => PackHashes {
                                        sha512: Some(digest.value),
                                        ..Default::default()
                                    },
                                };
                                let reference = match format {
                                    PackFormat::Modrinth => PackFileSource::Public {
                                        urls: vec![file.url.clone()],
                                        hashes: hashes.clone(),
                                    },
                                    PackFormat::Curseforge => PackFileSource::Platform {
                                        reference: version.reference(),
                                    },
                                };
                                record.references.push(ExactReference {
                                    source: reference,
                                    bytes: file.size,
                                    hashes: proof,
                                });
                            }
                        }
                    }
                    Err(e) if e.code == "downloadRestricted" => record.redistribution = Some(false),
                    Err(e)
                        if *mode == PackModMode::PreferReferences
                            && matches!(
                                e.code.as_str(),
                                "missingApiKey"
                                    | "network"
                                    | "rateLimited"
                                    | "notFound"
                                    | "sourceDisabled"
                            ) =>
                    {
                        warnings.push(format!("{path}：{}", e.message))
                    }
                    Err(e) => return Err(e),
                    _ => {}
                }
            }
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
        let pack = export_plan(
            *format,
            metadata.clone(),
            environment.clone(),
            *mode,
            &records,
        )?;
        review(&pack)?;
        self.validate_registration()?;
        super::archive::export(
            &pack, &sources, &trees, output, *overwrite, cancel, progress,
        )?;
        warnings.extend(pack.warnings);
        Ok(PackOutcome {
            instance_id: None,
            output: Some(output.path.display().to_string()),
            java_path: None,
            skipped_mods: vec![],
            warnings,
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
        "options.txt" | "servers.dat" => ui_text!("backend.personalData"),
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
        && matches!(
            root,
            "mods"
                | "config"
                | "defaultconfigs"
                | "scripts"
                | "kubejs"
                | "options.txt"
                | "servers.dat"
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
        )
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
