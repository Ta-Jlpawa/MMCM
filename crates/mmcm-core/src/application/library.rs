//! 首版独立模组库、具体文件组和手动应用。旧配置及恢复服务不参与本流程。
#[path = "mod_file_executor.rs"]
mod executor;
use super::file_access::{hash_if_exists, resolve_directory};
use super::instance_reader::{
    InstancePaths, InstanceReader, instance_paths, inventory_fingerprint, inventory_stamp,
    managed_name, read_indexed, read_jar,
};
pub use super::{migration, online};
use executor::{Change, Plan};
#[path = "append_plan.rs"]
mod append_plan;
#[path = "import_context.rs"]
mod import_context;
pub(crate) use append_plan::{AppendPreparation, AppendSource};
use import_context::ImportContext;
#[path = "library_delete.rs"]
mod deletion;
#[path = "library_roots.rs"]
mod roots;
use super::compatibility_policy::minecraft_support;
use super::library_rules::*;
use super::online_store::OnlineStore;
use super::{
    binary_files, instances,
    library_index::{self, FileIndex},
    scan,
};
use crate::storage::catalog::{CatalogStore, CatalogWrite};
use crate::{
    adapters::mod_icon,
    domain::*,
    storage::{GameDirectory, PortablePaths, platform},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};

pub use super::library_error::LibraryError;
use super::library_error::{Result, display, rule, uid};
#[derive(Clone)]
pub struct LibraryService {
    paths: PortablePaths,
    store: CatalogStore,
    executor: executor::ModFileExecutor,
    reader: InstanceReader,
}

impl LibraryService {
    pub fn open(paths: PortablePaths) -> Result<Self> {
        crate::storage::initialize_database(&paths.database())?;
        let _ = OnlineStore::initialize(&paths);
        let _ = FileIndex::initialize(paths.data_root());
        let service = Self {
            store: CatalogStore::new(paths.clone()),
            paths: paths.clone(),
            executor: executor::ModFileExecutor::default(),
            reader: InstanceReader::new(paths.clone()),
        };
        // 旧实例仅复制登记信息；不复制游戏文件，不清理旧快照。
        let old = instances::InstanceService::open(service.paths.clone())?.list()?;
        {
            let write = service.store.write()?;
            let state = LibraryCatalog {
                revision: 0,
                library_root: None,
                files: vec![],
                groups: vec![],
                tags: BTreeMap::new(),
                game_roots: vec![],
                recent_appends: BTreeMap::new(),
                instances: old
                    .into_iter()
                    .map(|i| ManagedInstance {
                        id: i.id,
                        name: i.name,
                        mods_directory: display(&Path::new(&i.game_directory).join("mods")),
                        directory: i.game_directory,
                        environment: i.environment,
                    })
                    .collect(),
            };
            write.initialize(state)?;
        }
        let state = service.load()?;
        let root = service.root(&state);
        if state.library_root.is_none() {
            fs::create_dir_all(&root)?;
        }
        if root.exists() {
            platform::directory_guard(&root)?;
        }
        Ok(service)
    }
    fn new_plan(&self, state: LibraryCatalog) -> Plan {
        Plan {
            scope: ChangeScope::default(),
            preview: LibraryPreview {
                messages: Default::default(),
                id: uid(),
                changes: vec![],
                notices: vec![],
                excluded: vec![],
                blockers: vec![],
                compatibility: vec![],
                skipped_items: vec![],
                conflicts: vec![],
                requires_confirmation: false,
                no_change: false,
            },
            base_revision: state.revision,
            next: state,
            changes: vec![],
            instance_deletion: None,
            checks: BTreeMap::new(),
            roots: BTreeMap::new(),
            directories: Vec::new(),
            inventories: Vec::new(),
            created: Instant::now(),
            dependency_only: BTreeSet::new(),
            imports: None,
            online_revision: OnlineStore::open(&self.paths)
                .map(|s| s.revision())
                .unwrap_or_default(),
        }
    }
    pub(crate) fn catalog_snapshot(&self) -> Result<LibraryCatalog> {
        self.load()
    }
    pub(crate) fn resolve_library_file(
        &self,
        catalog: &LibraryCatalog,
        id: &str,
    ) -> Result<PathBuf> {
        self.file_path(catalog, id)
    }
    pub(crate) fn execute_prepared(
        &self,
        id: &str,
        force: bool,
        cancel: &AtomicBool,
    ) -> Result<LibraryOutcome> {
        self.execute_inner(id, force, None, Some(cancel))
    }
    fn load(&self) -> Result<LibraryCatalog> {
        Ok(self.store.snapshot()?)
    }
    pub(crate) fn catalog_store(&self) -> CatalogStore {
        self.store.clone()
    }
    pub(crate) fn data_paths(&self) -> PortablePaths {
        self.paths.clone()
    }
    pub fn catalog_diagnostics(&self) -> crate::storage::catalog::CatalogDiagnostics {
        self.store.diagnostics()
    }
    pub fn instance_summary(&self) -> Result<InstanceDirectorySnapshot> {
        Ok(self.store.directories()?)
    }
    pub fn group_details(&self, id: &str) -> Result<Option<ModGroup>> {
        Ok(self.store.group(id)?)
    }
    pub fn recent_record(&self, id: &str) -> Result<Option<AppendRecord>> {
        Ok(self.store.recent_record(id)?)
    }
    fn root(&self, state: &LibraryCatalog) -> PathBuf {
        state
            .library_root
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.paths.data_root().join("library"))
    }
    pub fn library_directory(&self) -> Result<String> {
        Ok(display(&self.root(&self.load()?)))
    }
    pub fn icons(&self, hashes: &[String]) -> Result<BTreeMap<String, Option<Vec<u8>>>> {
        if hashes.len() > 32
            || hashes.iter().any(|h| {
                h.len() != 64
                    || !h
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
        {
            return Err(rule(ui_text!("errors.invalidIconRequest")));
        }
        let index = FileIndex::open(self.paths.data_root());
        let mut result = BTreeMap::new();
        let mut missing = BTreeSet::new();
        for hash in hashes {
            if let Some(icon) = index.as_ref().and_then(|i| i.icon(hash))
                && icon.as_ref().is_none_or(|bytes| mod_icon::valid_png(bytes))
            {
                result.insert(hash.clone(), icon);
            } else {
                missing.insert(hash.clone());
            }
        }
        if missing.is_empty() {
            return Ok(result);
        }
        // 一批只读取一次目录；优先复用库副本，其次使用已经浏览过的实例文件。
        let state = self.load()?;
        let mut sources = HashMap::new();
        for file in &state.files {
            if missing.contains(&file.sha256) && !file.missing {
                sources.insert(file.sha256.clone(), self.file_path(&state, &file.id)?);
            }
        }
        for (hash, path) in self.reader.cached_sources(&missing)? {
            sources.entry(hash).or_insert(path);
        }
        for hash in missing {
            let icon = sources.get(&hash).and_then(|path| {
                let stamp = library_index::stamp(path).ok()?;
                if binary_files::hash_file(path).ok()?.0 != hash {
                    return None;
                }
                let file = scan::open_read(path).ok()?;
                let icon = mod_icon::read(file);
                if library_index::stamp(path).ok()? != stamp {
                    return None;
                }
                if let Some(index) = &index {
                    index.put_icon(&hash, icon.as_deref());
                }
                icon
            });
            result.insert(hash, icon);
        }
        Ok(result)
    }
    fn file_path(&self, state: &LibraryCatalog, id: &str) -> Result<PathBuf> {
        uuid::Uuid::parse_str(id).map_err(|_| rule(ui_text!("errors.invalidLibraryFileID")))?;
        Ok(self.root(state).join(format!("{id}.jar")))
    }
    fn refresh(
        &self,
        state: &mut LibraryCatalog,
        write: &CatalogWrite<'_>,
        selected: Option<&BTreeSet<String>>,
    ) -> Result<()> {
        let original = serde_json::to_string(state)?;
        let mut index_cache = FileIndex::open(self.paths.data_root());
        let information = OnlineStore::open(&self.paths).ok();
        for index in 0..state.files.len() {
            if selected.is_some_and(|ids| !ids.contains(&state.files[index].id)) {
                continue;
            }
            let path = self.file_path(state, &state.files[index].id)?;
            match read_indexed(&path, index_cache.as_mut(), true) {
                Ok((hash, mods, issues)) => {
                    let f = &mut state.files[index];
                    f.sha256 = hash;
                    f.mods = mods;
                    if let Some(store) = &information {
                        let _ = store.force_information(&f.sha256, &f.mods);
                    }
                    f.issues = issues;
                    f.missing = false;
                }
                Err(_) => {
                    state.files[index].missing = true;
                }
            }
        }
        if serde_json::to_string(state)? != original {
            state.revision += 1;
            write.commit(state.revision - 1, state)?;
        }
        Ok(())
    }
    pub fn catalog(&self, refresh: bool) -> Result<LibraryCatalog> {
        let _lease = self.store.write()?;
        let mut state = self.load()?;
        if refresh {
            self.refresh(&mut state, &_lease, None)?;
        }
        if refresh {
            self.store_information(
                state
                    .files
                    .iter()
                    .map(|f| (f.sha256.as_str(), f.mods.as_slice())),
            );
        }
        Ok(state)
    }
    pub fn instance_files(&self, id: &str) -> Result<Vec<InstanceFile>> {
        self.instance_files_refresh(id, false)
    }
    pub fn instance_files_refresh(&self, id: &str, refresh: bool) -> Result<Vec<InstanceFile>> {
        let directories = self.store.directories()?;
        let instance = directories
            .instances
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(|| rule(ui_text!("errors.instanceNotFound")))?;
        self.scan_instance(instance, refresh)
    }
    fn scan_instance(
        &self,
        instance: &ManagedInstance,
        refresh: bool,
    ) -> Result<Vec<InstanceFile>> {
        let files = self.reader.read(instance, refresh)?;
        self.store_information(files.iter().map(|f| (f.sha256.as_str(), f.mods.as_slice())));
        Ok(files)
    }
    fn store_information<'a>(&self, files: impl Iterator<Item = (&'a str, &'a [ModDeclaration])>) {
        if let Ok(store) = OnlineStore::open(&self.paths) {
            let _ = store.information_many(&files.collect::<Vec<_>>());
        }
    }
    pub fn instance_counts(&self) -> Result<BTreeMap<String, Option<usize>>> {
        self.instance_counts_selected(None)
    }
    pub fn instance_counts_selected(
        &self,
        ids: Option<&[String]>,
    ) -> Result<BTreeMap<String, Option<usize>>> {
        let state = self.store.directories()?;
        Ok(state
            .instances
            .iter()
            .filter(|i| ids.is_none_or(|ids| ids.contains(&i.id)))
            .map(|i| {
                (
                    i.id.clone(),
                    instance_paths(i).ok().map(|paths| paths.files.len()),
                )
            })
            .collect())
    }
    pub fn detect(&self, path: &str) -> Result<InstanceEnvironment> {
        let root = GameDirectory::open(Path::new(path))?;
        Ok(scan::detect_environment(&root, &AtomicBool::new(false)).unwrap_or_default())
    }
    pub fn minecraft_matches(&self, version: &str) -> Result<Vec<String>> {
        if version.is_empty() || version.len() > 128 || version.chars().any(char::is_control) {
            return Err(rule(ui_text!("errors.invalidMinecraftVersion")));
        }
        let online = OnlineStore::open(&self.paths).ok();
        let catalog = self.load()?;
        let information = online
            .as_ref()
            .and_then(|s| {
                s.information_many(
                    &catalog
                        .files
                        .iter()
                        .map(|f| (f.sha256.as_str(), f.mods.as_slice()))
                        .collect::<Vec<_>>(),
                )
                .ok()
            })
            .unwrap_or_default();
        Ok(catalog
            .files
            .into_iter()
            .filter(|file| {
                if let Some(stored) = information.get(&file.sha256) {
                    stored.matches(version)
                } else {
                    minecraft_support(&file.mods, version, None) == Some(true)
                }
            })
            .map(|f| f.id)
            .collect())
    }

    pub fn folder(&self, id: Option<&str>, mods: bool) -> Result<String> {
        let _lease = self.store.write()?;
        let state = self.load()?;
        let path = if let Some(id) = id {
            let i = find_instance(&state, id)?;
            PathBuf::from(if mods {
                &i.mods_directory
            } else {
                &i.directory
            })
        } else {
            self.root(&state)
        };
        if mods && id.is_some() && !path.exists() {
            self.check_overlap(&state)?;
            let parent = path
                .parent()
                .ok_or_else(|| rule(ui_text!("errors.modsParentFolderUnavailable")))?;
            let parent = GameDirectory::open(parent)?;
            let _guard = platform::directory_guard(parent.path())?;
            let _lock = platform::DirectoryMutex::acquire("Instance", &parent.identity)?;
            fs::create_dir(&path)?;
        }
        Ok(display(GameDirectory::open(&path)?.path()))
    }
    pub fn preview(&self, intent: LibraryIntent) -> Result<LibraryPreview> {
        // 旧批量入口与新状态编辑共用一次计划和失败回退。
        let intent = match intent {
            LibraryIntent::InstanceAction {
                instance_id,
                paths,
                action,
                ..
            } if matches!(action.as_str(), "enable" | "disable") => {
                LibraryIntent::SetInstanceStates {
                    instance_id,
                    files: paths
                        .into_iter()
                        .map(|path| InstanceFileState {
                            path,
                            enabled: action == "enable",
                        })
                        .collect(),
                }
            }
            other => other,
        };
        let _lease = self.store.write()?;
        let mut state = self.load()?;
        let selected = match &intent {
            LibraryIntent::Apply {
                group_id, file_ids, ..
            } => {
                if let Some(id) = group_id {
                    find_group(&state, id)?
                        .entries
                        .iter()
                        .map(|e| e.file_id.clone())
                        .collect()
                } else {
                    file_ids.iter().cloned().collect()
                }
            }
            LibraryIntent::ReplaceFile { id, .. } => BTreeSet::from([id.clone()]),
            LibraryIntent::LibraryRoot { .. } => state.files.iter().map(|f| f.id.clone()).collect(),
            _ => BTreeSet::new(),
        };
        if !selected.is_empty() {
            self.refresh(&mut state, &_lease, Some(&selected))?;
        }
        let original = serde_json::to_string(&state)?;
        let mut plan = self.new_plan(state);
        self.check_overlap(&plan.next)?;
        let current_root = self.root(&plan.next);
        if current_root.exists() {
            capture_root(&mut plan, &current_root)?;
        }
        for id in &selected {
            let file = find_file(&plan.next, id)?;
            if !file.missing {
                plan.checks
                    .insert(self.file_path(&plan.next, id)?, Some(file.sha256.clone()));
            }
        }
        match intent {
            LibraryIntent::Import { paths, instance_id } => {
                let mut entries = Vec::new();
                for path in bounded(paths)? {
                    if let Some(file_id) = self.import(&mut plan, Path::new(&path))? {
                        entries.push(GroupEntry {
                            file_id,
                            enabled: true,
                        });
                    }
                }
                if let Some(id) = instance_id {
                    self.apply(&mut plan, &id, &entries, "append")?;
                }
            }
            LibraryIntent::DeleteFiles { ids } => {
                for id in bounded(ids)? {
                    let f = find_file(&plan.next, &id)?.clone();
                    affected_groups(&mut plan, &id);
                    let path = self.file_path(&plan.next, &id)?;
                    if !f.missing {
                        change(&mut plan, path, None)?;
                    }
                    for g in &mut plan.next.groups {
                        g.entries.retain(|e| e.file_id != id);
                    }
                    plan.next.files.retain(|f| f.id != id);
                    plan.preview.changes.push(format!(
                        ui_text!("backend.removeFromTheLibraryKeepInstanceCopies"),
                        name = f.name
                    ));
                }
            }
            LibraryIntent::ReplaceFile { id, path } => {
                let old = find_file(&plan.next, &id)?.clone();
                let source = fs::canonicalize(path)?;
                let (hash, mods, issues) = read_jar(&source)?;
                plan.checks.insert(source.clone(), Some(hash.clone()));
                affected_groups(&mut plan, &id);
                let target = self.file_path(&plan.next, &id)?;
                change(&mut plan, target, Some(source))?;
                let f = plan
                    .next
                    .files
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or_else(|| rule(ui_text!("errors.fileNotFound")))?;
                f.sha256 = hash;
                f.mods = mods;
                f.issues = issues;
                f.missing = false;
                plan.preview.changes.push(format!(
                    ui_text!("backend.replaceInTheLibraryKeepGroupEnablement"),
                    name = old.name
                ));
                validate_groups(&plan.next, &mut plan.preview.blockers, false);
            }
            LibraryIntent::SaveGroup { mut group } => {
                validate_name(&group.name)?;
                validate_group_environment(
                    &group,
                    !plan.next.groups.iter().any(|g| g.id == group.id),
                )?;
                group.minecraft_version = group.minecraft_version.map(|v| v.trim().to_owned());
                if group.note.len() > 4000 {
                    return Err(rule(ui_text!("errors.noteTooLong")));
                }
                if group.id.is_empty() {
                    group.id = uid();
                }
                if group.entries.len() > 10000 {
                    return Err(rule(ui_text!("errors.tooManyGroupFiles")));
                }
                for e in &group.entries {
                    find_file(&plan.next, &e.file_id)?;
                }
                if let Some(saved) = plan.next.groups.iter_mut().find(|g| g.id == group.id) {
                    *saved = group.clone();
                } else {
                    plan.next.groups.push(group.clone());
                }
                validate_group(&plan.next, &group, &mut plan.preview.blockers, false);
                plan.preview.changes.push(format!(
                    ui_text!("backend.saveGroupItemsInstancesUnchanged"),
                    name = group.name,
                    count = group.entries.len()
                ));
            }
            LibraryIntent::DeleteGroup { id } => {
                let name = find_group(&plan.next, &id)?.name.clone();
                plan.next.groups.retain(|g| g.id != id);
                plan.preview.changes.push(format!(
                    ui_text!("backend.removeGroupKeepLibraryFilesAndInstances"),
                    name = name
                ));
            }
            LibraryIntent::CopyGroup { id, name } => {
                validate_name(&name)?;
                let mut g = find_group(&plan.next, &id)?.clone();
                validate_group_environment(&g, true)?;
                g.id = uid();
                g.name = name;
                plan.next.groups.push(g);
                plan.preview
                    .changes
                    .push(ui_text!("backend.copyGroupAndKeepEnabledStates").into());
            }
            LibraryIntent::Repair {
                old_id,
                new_id,
                group_id,
            } => {
                let f = find_file(&plan.next, &new_id)?;
                if f.missing {
                    return Err(rule(ui_text!(
                        "errors.replacementMissingImportOrRefreshFirst"
                    )));
                }
                if let Some(id) = &group_id {
                    find_group(&plan.next, id)?;
                }
                for g in &mut plan.next.groups {
                    if group_id.as_ref().is_none_or(|id| g.id == *id) {
                        for e in &mut g.entries {
                            if e.file_id == old_id {
                                e.file_id = new_id.clone();
                            }
                        }
                    }
                }
                validate_groups(&plan.next, &mut plan.preview.blockers, false);
                plan.preview
                    .changes
                    .push(ui_text!("backend.repairGroupReferencesAndKeepEnabledStates").into());
            }
            LibraryIntent::Tags { mod_id, tags } => {
                if mod_id.is_empty() {
                    return Err(rule(ui_text!("errors.cannotTagAnUnknownIdentity")));
                }
                let tags = bounded(tags)?
                    .into_iter()
                    .map(|t| t.trim().to_owned())
                    .filter(|t| !t.is_empty())
                    .collect::<BTreeSet<_>>();
                if tags.iter().any(|t| t.len() > 100) {
                    return Err(rule(ui_text!("errors.tagTooLong")));
                }
                plan.next.tags.insert(mod_id, tags.into_iter().collect());
                plan.preview
                    .changes
                    .push(ui_text!("backend.saveTagsForAllVersionsOfThis").into());
            }
            LibraryIntent::SaveInstance {
                mut instance,
                import_mods,
            } => {
                validate_name(&instance.name)?;
                let game = GameDirectory::open(Path::new(&instance.directory))?;
                instance.directory = display(game.path());
                if instance.mods_directory.trim().is_empty() {
                    instance.mods_directory = display(&game.path().join("mods"));
                }
                let mods = Path::new(&instance.mods_directory);
                if !mods.is_absolute() {
                    return Err(rule(ui_text!("errors.useAnAbsoluteModsPath")));
                }
                let mods = resolve_directory(mods)?;
                instance.mods_directory = display(&mods);
                let detected =
                    scan::detect_environment(&game, &AtomicBool::new(false)).unwrap_or_default();
                if !instance.environment.manual {
                    instance.environment = detected.clone();
                }
                if instance.id.is_empty()
                    && (detected.loader == LoaderKind::Vanilla
                        || !instance.environment.loader.supports_mods())
                {
                    plan.preview.excluded.push(format!(
                        ui_text!("errors.notRegistered"),
                        path = instance.name,
                        reason = if detected.loader == LoaderKind::Vanilla
                            || instance.environment.loader == LoaderKind::Vanilla
                        {
                            ui_text!("errors.vanillaMinecraftCannotLoadModsDirectly")
                        } else {
                            ui_text!("errors.unknownLoaderConfirmASupportedLoaderAnd")
                        }
                    ));
                    plan.preview.blockers.push(
                        ui_text!("errors.instanceDoesNotMeetModdedInstanceRequirements").into(),
                    );
                    return self.finish_preview(plan, original);
                }
                if plan.next.instances.iter().any(|i| {
                    i.id != instance.id
                        && GameDirectory::open(Path::new(&i.directory))
                            .is_ok_and(|other| other.identity == game.identity)
                }) {
                    return Err(rule(ui_text!(
                        "errors.folderAlreadyRegisteredEditTheExistingInstance"
                    )));
                }
                if instance.id.is_empty() {
                    instance.id = uid();
                }
                if import_mods {
                    for f in self.scan_instance(&instance, false)? {
                        self.import(&mut plan, Path::new(&f.path))?;
                    }
                }
                shared_notice(&plan.next, &instance, &mut plan.preview.notices);
                plan.next.instances.retain(|i| i.id != instance.id);
                plan.next.instances.push(instance);
                roots::regroup(&mut plan.next);
                self.check_overlap(&plan.next)?;
                plan.preview.changes.push(
                    ui_text!("backend.registerInstanceWithoutChangingMinecraftOrMods").into(),
                );
            }
            LibraryIntent::RemoveInstance { id } => {
                find_instance(&plan.next, &id)?;
                plan.next.instances.retain(|i| i.id != id);
                roots::regroup(&mut plan.next);
                plan.preview
                    .changes
                    .push(ui_text!("backend.stopManagingThisInstanceAndKeepAll").into());
            }
            LibraryIntent::DeleteInstance { id, directory } => {
                let instance = find_instance(&plan.next, &id)?;
                if instance.directory != directory {
                    return Err(rule(ui_text!(
                        "errors.instanceFolderChangedConfirmDeletionScopeAgain"
                    )));
                }
                plan.instance_deletion = Some(self.plan_instance_deletion(&plan.next, instance)?);
                plan.next.instances.retain(|i| i.id != id);
                roots::regroup(&mut plan.next);
                plan.preview.changes.push(format!(
                    ui_text!("backend.permanentlyDeleteAndItsContents"),
                    path = directory
                ));
            }
            LibraryIntent::AddGameRoot { path, isolated } => {
                let root = GameDirectory::open(Path::new(&path))?;
                if plan.next.game_roots.iter().any(|r| {
                    GameDirectory::open(Path::new(&r.directory))
                        .is_ok_and(|other| other.identity == root.identity)
                }) {
                    return Err(rule(ui_text!("errors.gameFolderAlreadyRegisteredRescanIt")));
                }
                let id = uid();
                plan.next.game_roots.push(ManagedGameRoot {
                    id: id.clone(),
                    directory: display(root.path()),
                    isolated,
                    instance_ids: vec![],
                });
                self.plan_game_root(&mut plan, &id)?;
            }
            LibraryIntent::ScanGameRoot { id } => self.plan_game_root(&mut plan, &id)?,
            LibraryIntent::RemoveGameRoot { id } => {
                let root = plan
                    .next
                    .game_roots
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or_else(|| rule(ui_text!("errors.gameFolderNotFound")))?
                    .clone();
                plan.next
                    .instances
                    .retain(|i| !root.instance_ids.contains(&i.id));
                plan.next.game_roots.retain(|r| r.id != id);
                plan.preview.changes.push(format!(
                    ui_text!("backend.removeGameFolderAndStopManagingInstances"),
                    path = root.directory,
                    count = root.instance_ids.len()
                ));
            }
            LibraryIntent::LibraryRoot { path } => {
                let root = Path::new(&path);
                if !root.is_absolute() {
                    return Err(rule(ui_text!("errors.useAnAbsoluteLibraryPath")));
                }
                let root = resolve_directory(root)?;
                if !root.exists() {
                    capture_root(
                        &mut plan,
                        root.parent()
                            .ok_or_else(|| rule(ui_text!("errors.invalidLibraryPath")))?,
                    )?;
                    plan.directories.push(root.clone());
                }
                let old = plan.next.clone();
                plan.next.library_root = Some(display(&root));
                self.check_overlap(&plan.next)?;
                capture_root(&mut plan, &root)?;
                for f in &old.files {
                    let to = self.file_path(&plan.next, &f.id)?;
                    if f.missing {
                        if hash_if_exists(&to)?.as_deref() == Some(f.sha256.as_str()) {
                            plan.checks.insert(to, Some(f.sha256.clone()));
                            if let Some(file) = plan.next.files.iter_mut().find(|v| v.id == f.id) {
                                file.missing = false;
                            }
                            plan.preview.notices.push(format!(
                                ui_text!("backend.reconnectMovedLibraryFile"),
                                path = f.name
                            ));
                        } else {
                            plan.preview.notices.push(format!(
                                ui_text!("errors.isStillMissingRepairOrRemoveBefore"),
                                name = f.name
                            ));
                        }
                        continue;
                    }
                    let from = self.file_path(&old, &f.id)?;
                    if fs::canonicalize(&from)?.parent() == Some(root.as_path()) {
                        continue;
                    }
                    if to.exists() {
                        if hash_if_exists(&to)?.as_deref() == Some(f.sha256.as_str()) {
                            plan.checks.insert(to, Some(f.sha256.clone()));
                            continue;
                        }
                        plan.preview.blockers.push(format!(
                            ui_text!("errors.newLibraryTargetExists"),
                            path = display(&to)
                        ));
                        continue;
                    }
                    change(&mut plan, to, Some(from))?;
                }
                plan.preview
                    .changes
                    .push(ui_text!("backend.copyLibraryToTheNewLocationManage").into());
            }
            LibraryIntent::Apply {
                instance_id,
                group_id,
                file_ids,
                mode,
            } => {
                let entries = if let Some(id) = group_id {
                    let g = find_group(&plan.next, &id)?.clone();
                    validate_group(&plan.next, &g, &mut plan.preview.blockers, true);
                    g.entries
                } else {
                    bounded(file_ids)?
                        .into_iter()
                        .map(|file_id| GroupEntry {
                            file_id,
                            enabled: true,
                        })
                        .collect()
                };
                self.apply(&mut plan, &instance_id, &entries, &mode)?;
            }
            LibraryIntent::SetInstanceStates { instance_id, files } => {
                let instance = find_instance(&plan.next, &instance_id)?.clone();
                self.plan_instance_states(&mut plan, &instance, files)?;
            }
            LibraryIntent::InstanceAction {
                instance_id,
                paths,
                action,
                target_id,
                group_name,
                group_environment,
            } => {
                let instance = find_instance(&plan.next, &instance_id)?.clone();
                let selected = bounded(paths)?;
                let inventory = instance_paths(&instance)?;
                let mut chosen = Vec::new();
                for (path, enabled) in &inventory.files {
                    if selected.contains(&display(path)) {
                        let (sha256, mods, issues) = read_jar(path)?;
                        plan.checks.insert(path.clone(), Some(sha256.clone()));
                        chosen.push(InstanceFile {
                            path: display(path),
                            name: path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .trim_end_matches(".disabled")
                                .to_owned(),
                            sha256,
                            mods,
                            issues,
                            enabled: *enabled,
                        });
                    }
                }
                if chosen.len() != selected.iter().collect::<BTreeSet<_>>().len() {
                    return Err(rule(ui_text!(
                        "errors.instanceFilesChangedRefreshAndSelectAgain"
                    )));
                }
                if action == "copy" {
                    let target = target_id
                        .as_deref()
                        .ok_or_else(|| rule(ui_text!("errors.chooseATargetInstance")))?;
                    if target == instance_id {
                        return Err(rule(ui_text!("errors.chooseADifferentTargetInstance")));
                    }
                    let mut sources = Vec::new();
                    for f in chosen {
                        let path = PathBuf::from(&f.path);
                        capture_root(
                            &mut plan,
                            path.parent()
                                .ok_or_else(|| rule(ui_text!("errors.invalidSourceFolder")))?,
                        )?;
                        sources.push((
                            LibraryFile {
                                id: f.sha256.clone(),
                                name: f.name,
                                sha256: f.sha256,
                                mods: f.mods,
                                issues: f.issues,
                                missing: false,
                            },
                            f.enabled,
                            path,
                        ));
                    }
                    self.apply_sources(&mut plan, target, sources, "append")?;
                } else if matches!(action.as_str(), "import" | "group") {
                    let mut entries = Vec::new();
                    for f in chosen {
                        if let Some(id) = self.import(&mut plan, Path::new(&f.path))? {
                            entries.push(GroupEntry {
                                file_id: id,
                                enabled: f.enabled,
                            });
                        }
                    }
                    if action == "group" {
                        let name = group_name.unwrap_or_else(|| instance.name.clone());
                        validate_name(&name)?;
                        let environment =
                            group_environment.unwrap_or_else(|| instance.environment.clone());
                        let g = ModGroup {
                            id: uid(),
                            name,
                            note: ui_text!("backend.aCollectionOfMods").into(),
                            loader: environment.loader,
                            minecraft_version: environment
                                .minecraft_version
                                .map(|v| v.trim().to_owned()),
                            entries,
                        };
                        validate_group_environment(&g, true)?;
                        validate_group(&plan.next, &g, &mut plan.preview.blockers, false);
                        plan.preview.changes.push(format!(
                            ui_text!("backend.createGroupFromInstanceAndKeepEnabled"),
                            name = g.name
                        ));
                        plan.next.groups.push(g);
                    }
                } else if action == "remove" {
                    self.capture_inventory(&mut plan, &instance)?;

                    for f in chosen {
                        change(&mut plan, PathBuf::from(&f.path), None)?;
                    }
                } else {
                    return Err(rule(ui_text!("errors.unsupportedInstanceAction")));
                }
            }
        }
        self.finish_preview(plan, original)
    }

    fn finish_preview(&self, mut plan: Plan, original: String) -> Result<LibraryPreview> {
        plan.imports = None;
        self.check_overlap(&plan.next)?;
        let same = serde_json::to_string(&plan.next)? == original;
        plan.preview.no_change =
            same && plan.changes.is_empty() && plan.preview.blockers.is_empty();
        if plan.preview.no_change {
            plan.preview.changes.clear();
        }
        plan.next.revision = plan.base_revision + 1;
        plan.scope = executor::change_scope(&serde_json::from_str(&original)?, &plan)?;
        let mut result = plan.preview.clone();
        result.messages = crate::domain::UiMessage::list(
            result
                .changes
                .iter()
                .chain(&result.notices)
                .chain(&result.excluded)
                .chain(&result.blockers)
                .chain(&result.compatibility)
                .chain(result.skipped_items.iter().map(|item| &item.message)),
        );
        self.executor.register(plan)?;
        Ok(result)
    }

    fn plan_instance_states(
        &self,
        plan: &mut Plan,
        instance: &ManagedInstance,
        files: Vec<InstanceFileState>,
    ) -> Result<()> {
        if files.iter().any(|f| f.enabled) && !instance.environment.loader.supports_mods() {
            plan.preview
                .blockers
                .push(ui_text!("errors.confirmASupportedLoaderBeforeEnablingMods").into());
            return Ok(());
        }
        let paths = bounded(files.iter().map(|f| f.path.clone()).collect())?;
        if paths.len() != files.len() {
            return Err(rule(ui_text!("errors.cannotSetTheSamePathTwice")));
        }
        if files.is_empty() {
            return Ok(());
        }
        let requested = files
            .into_iter()
            .map(|f| (f.path, f.enabled))
            .collect::<BTreeMap<_, _>>();
        self.capture_inventory(plan, instance)?;
        let inventory = instance_paths(instance)?;
        let mut seen = 0;
        let mut changed = BTreeSet::new();
        let mut enabled_files = Vec::new();
        for (source, enabled) in &inventory.files {
            let source_text = display(source);
            let Some(desired) = requested.get(&source_text) else {
                continue;
            };
            seen += 1;
            if enabled == desired {
                continue;
            }
            let (sha256, mods, issues) = read_jar(source)?;
            plan.checks.insert(source.clone(), Some(sha256.clone()));
            let name = source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .trim_end_matches(".disabled")
                .to_owned();
            let target = Path::new(&instance.mods_directory).join(if *desired {
                name.clone()
            } else {
                format!("{name}.disabled")
            });
            if target.exists() {
                plan.preview.blockers.push(format!(
                    ui_text!("errors.duplicateStateTarget"),
                    path = display(&target)
                ));
                continue;
            }
            change(plan, target.clone(), Some(source.clone()))?;
            change(plan, source.clone(), None)?;
            changed.insert(source_text);
            if *desired {
                enabled_files.push(InstanceFile {
                    path: display(&target),
                    name,
                    sha256,
                    mods,
                    issues,
                    enabled: true,
                });
            }
        }
        if seen != requested.len() {
            return Err(rule(ui_text!(
                "errors.instanceFilesChangedRefreshAndSelectAgain"
            )));
        }
        if !enabled_files.is_empty() {
            let mut available = self.scan_instance(instance, false)?;
            available.retain(|f| !changed.contains(&f.path));
            available.extend(enabled_files.clone());
            check_compatibility(
                instance,
                &enabled_files,
                &available,
                &mut plan.preview,
                OnlineStore::open(&self.paths).ok().as_ref(),
                &plan.dependency_only,
            );
        }

        Ok(())
    }

    fn check_overlap(&self, state: &LibraryCatalog) -> Result<()> {
        let Ok(root) = resolve_directory(&self.root(state)) else {
            return Ok(());
        };
        for game_root in &state.game_roots {
            if let Ok(other) = resolve_directory(Path::new(&game_root.directory))
                && (root.starts_with(&other) || other.starts_with(&root))
            {
                return Err(rule(ui_text!("errors.libraryAndGameRootMustNotOverlap")));
            }
        }
        for i in &state.instances {
            for p in [&i.directory, &i.mods_directory] {
                if let Ok(other) = resolve_directory(Path::new(p))
                    && (root.starts_with(&other) || other.starts_with(&root))
                {
                    return Err(rule(ui_text!("errors.libraryGameAndModsFoldersMustNot")));
                }
            }
        }
        Ok(())
    }
    fn import(&self, plan: &mut Plan, path: &Path) -> Result<Option<String>> {
        let mut context = plan
            .imports
            .take()
            .unwrap_or_else(|| ImportContext::new(&plan.next, &self.paths));
        let result = self.import_with(plan, path, &mut context);
        plan.imports = Some(context);
        result
    }
    fn import_with(
        &self,
        plan: &mut Plan,
        path: &Path,
        context: &mut ImportContext,
    ) -> Result<Option<String>> {
        if !self.root(&plan.next).is_dir() {
            return Err(rule(ui_text!(
                "errors.libraryUnavailableChooseAWritableFolderIn"
            )));
        }
        let path = fs::canonicalize(path)?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| rule(ui_text!("errors.invalidFileName")))?
            .trim_end_matches(".disabled")
            .to_owned();
        if !name.to_ascii_lowercase().ends_with(".jar") {
            return Err(rule(ui_text!("errors.chooseAJAROrDisabledJAR")));
        }
        let (hash, mods, issues) = read_jar(&path)?;
        if let Some(store) = &context.information {
            let _ = store.information(&hash, &mods);
        }
        plan.checks.insert(path.clone(), Some(hash.clone()));
        let incoming_key = version_key(&mods);
        let mut candidates = context.hashes.get(&hash).cloned().unwrap_or_default();
        if let Some(indices) = incoming_key
            .as_ref()
            .and_then(|key| context.versions.get(key))
        {
            candidates.extend(indices);
        }
        for position in candidates {
            let id = plan.next.files[position].id.clone();
            let stored = self.file_path(&plan.next, &id)?;
            if plan
                .changes
                .iter()
                .any(|c| c.path == stored && c.after.is_some())
            {
                continue;
            }
            let current = read_indexed(&stored, context.files.as_mut(), false);
            if let Some(file) = plan.next.files.get_mut(position) {
                match current {
                    Ok((sha256, mods, issues)) => {
                        file.sha256 = sha256;
                        file.mods = mods;
                        file.issues = issues;
                        file.missing = false;
                    }
                    Err(_) => file.missing = true,
                }
                context.update(position, file);
            }
        }
        if let Some(file) = context
            .hashes
            .get(&hash)
            .into_iter()
            .flatten()
            .map(|i| &plan.next.files[*i])
            .find(|f| !f.missing)
            .cloned()
        {
            let stored = self.file_path(&plan.next, &file.id)?;
            if plan
                .changes
                .iter()
                .any(|c| c.path == stored && c.after.as_deref() == Some(hash.as_str()))
            {
                plan.preview.notices.push(format!(
                    ui_text!("backend.reusedIdenticalFile"),
                    name = name
                ));
                return Ok(Some(file.id));
            }
            if hash_if_exists(&stored)?.as_deref() == Some(hash.as_str()) {
                plan.checks.insert(stored, Some(hash.clone()));
                plan.preview.notices.push(format!(
                    ui_text!("backend.reusedIdenticalFile"),
                    name = name
                ));
                return Ok(Some(file.id));
            }
            if let Some(stale) = plan.next.files.iter_mut().find(|f| f.id == file.id) {
                stale.missing = true;
            }
        }
        if let Some(key) = version_key(&mods)
            && context
                .versions
                .get(&key)
                .into_iter()
                .flatten()
                .any(|i| !plan.next.files[*i].missing)
        {
            let issue = OperationNotice {
                code: "sameVersionDifferentContent".into(),
                target: display(&path),
                message: format!(
                    ui_text!("backend.skippedDifferingContentsForTheSameVersion"),
                    name = name
                ),
            };
            plan.preview.skipped_items.push(issue.clone());
            plan.preview.conflicts.push(issue);
            plan.preview.requires_confirmation = true;
            return Ok(None);
        }
        let id = uid();
        let target = self.file_path(&plan.next, &id)?;
        change(plan, target, Some(path))?;
        plan.next.files.push(LibraryFile {
            id: id.clone(),
            name: name.clone(),
            sha256: hash,
            mods,
            issues,
            missing: false,
        });
        context.update(
            plan.next.files.len() - 1,
            plan.next.files.last().expect("刚加入文件"),
        );
        plan.preview
            .changes
            .push(format!(ui_text!("backend.importToLibrary"), name = name));
        Ok(Some(id))
    }
    fn capture_inventory(
        &self,
        plan: &mut Plan,
        instance: &ManagedInstance,
    ) -> Result<InstancePaths> {
        capture_root(plan, Path::new(&instance.directory))?;
        capture_root(plan, Path::new(&instance.mods_directory))?;
        let inventory = instance_paths(instance)?;
        plan.inventories
            .push((instance.clone(), inventory_fingerprint(&inventory)?));
        shared_notice(&plan.next, instance, &mut plan.preview.notices);
        Ok(inventory)
    }
    fn apply(&self, plan: &mut Plan, id: &str, entries: &[GroupEntry], mode: &str) -> Result<()> {
        validate_group(
            &plan.next,
            &ModGroup {
                id: String::new(),
                name: ui_text!("backend.targetSet").into(),
                note: String::new(),
                loader: LoaderKind::Unknown,
                minecraft_version: None,
                entries: entries.to_vec(),
            },
            &mut plan.preview.blockers,
            true,
        );
        let mut desired = Vec::new();
        for e in entries {
            let file = find_file(&plan.next, &e.file_id)?.clone();
            let path = self.file_path(&plan.next, &file.id)?;
            let source = plan
                .changes
                .iter()
                .find(|c| c.path == path)
                .and_then(|c| c.source.clone())
                .unwrap_or(path);
            desired.push((file, e.enabled, source));
        }
        self.apply_sources(plan, id, desired, mode)
    }
    fn apply_sources(
        &self,
        plan: &mut Plan,
        id: &str,
        desired: Vec<(LibraryFile, bool, PathBuf)>,
        mode: &str,
    ) -> Result<()> {
        if !matches!(mode, "append" | "switch") {
            return Err(rule(ui_text!("errors.invalidApplyMode")));
        }
        let instance = find_instance(&plan.next, id)?.clone();
        if !desired.is_empty() && !instance.environment.loader.supports_mods() {
            plan.preview
                .blockers
                .push(ui_text!("errors.confirmASupportedLoaderBeforeAddingMods").into());
            return Ok(());
        }
        if mode == "append" && desired.is_empty() {
            plan.preview
                .notices
                .push(ui_text!("backend.emptyGroupNothingToAdd").into());
            return Ok(());
        }
        let inventory = self.capture_inventory(plan, &instance)?;
        let current = self.reader.read_inventory(&instance, false, &inventory)?;
        self.store_information(
            current
                .iter()
                .map(|f| (f.sha256.as_str(), f.mods.as_slice())),
        );
        let mut declared = BTreeSet::new();
        for (f, _, _) in &desired {
            for id in ids(&f.mods) {
                if !declared.insert(id.clone()) {
                    plan.preview.blockers.push(format!(
                        ui_text!("errors.duplicateModIDInSelection"),
                        id = id
                    ));
                }
            }
        }
        let mut after: BTreeMap<String, InstanceFile> = if mode == "switch" {
            BTreeMap::new()
        } else {
            current
                .iter()
                .map(|f| (f.path.clone(), f.clone()))
                .collect()
        };
        let mut by_hash: HashMap<&str, Vec<&InstanceFile>> = HashMap::new();
        let mut by_id: HashMap<String, BTreeSet<usize>> = HashMap::new();
        let mut by_path = HashMap::new();
        for (index, file) in current.iter().enumerate() {
            by_hash.entry(&file.sha256).or_default().push(file);
            for id in ids(&file.mods) {
                by_id.entry(id).or_default().insert(index);
            }
            by_path.insert(Path::new(&file.path), file);
        }
        let mut checked = Vec::new();
        let mut removes = BTreeSet::new();
        let mut outputs = BTreeSet::new();
        if mode == "switch" {
            for f in &current {
                removes.insert(f.path.clone());
            }
            if desired.is_empty() {
                plan.preview
                    .notices
                    .push(ui_text!("backend.switchingToAnEmptyGroupRemovesManaged").into());
            }
        }
        for (f, enabled, source) in desired {
            if f.missing {
                continue;
            }
            let same = by_hash.get(f.sha256.as_str()).cloned().unwrap_or_default();
            let identities = ids(&f.mods);
            let matching = identities
                .iter()
                .filter_map(|id| by_id.get(id))
                .flatten()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|index| &current[index])
                .collect::<Vec<_>>();
            let existing = if same.len() == 1 {
                Some(same[0])
            } else if mode == "append" && same.len() > 1 {
                plan.preview.blockers.push(format!(
                    ui_text!("errors.hasMultipleIdenticalOldFilesCleanUp"),
                    name = f.name
                ));
                continue;
            } else if mode == "append" && matching.len() > 1 {
                plan.preview.blockers.push(format!(
                    ui_text!("errors.matchesMultipleOldFilesCleanUpThe"),
                    name = f.name
                ));
                continue;
            } else if mode == "append" {
                matching.first().copied()
            } else {
                None
            };
            let name = existing
                .filter(|v| v.sha256 == f.sha256)
                .map(|v| v.name.clone())
                .unwrap_or_else(|| f.name.clone());
            let target = Path::new(&instance.mods_directory).join(if enabled {
                name.clone()
            } else {
                format!("{name}.disabled")
            });
            let key = display(&target).to_lowercase();
            if !outputs.insert(key) {
                plan.preview
                    .blockers
                    .push(format!(ui_text!("errors.duplicateTargetName"), name = name));
                continue;
            }
            let occupied = by_path.get(target.as_path()).copied();
            if target.exists() && occupied.is_none() {
                plan.preview.blockers.push(format!(
                    ui_text!("errors.conflictsWithUnmanagedFile"),
                    name = name
                ));
                continue;
            }
            if let Some(o) = occupied
                && o.sha256 != f.sha256
                && (mode == "append" && existing.is_none_or(|e| e.path != o.path)
                    || ids(&o.mods).is_empty())
            {
                plan.preview.blockers.push(format!(
                    ui_text!("errors.unclearReplacementTarget"),
                    name = name
                ));
                continue;
            }
            if let Some(e) = existing {
                after.remove(&e.path);
                if Path::new(&e.path) != target {
                    removes.insert(e.path.clone());
                }
            }
            removes.remove(&display(&target));
            change(plan, target.clone(), Some(source))?;
            let applied = InstanceFile {
                path: display(&target),
                name,
                sha256: f.sha256,
                enabled,
                mods: f.mods,
                issues: f.issues,
            };
            checked.push(applied.clone());
            after.insert(applied.path.clone(), applied);
        }
        for path in removes {
            change(plan, PathBuf::from(&path), None)?;
            after.remove(&path);
        }
        let other = fs::read_dir(&instance.mods_directory)
            .into_iter()
            .flatten()
            .filter_map(std::result::Result::ok)
            .filter(|e| !managed_name(&e.file_name().to_string_lossy()))
            .count();
        if other > 0 {
            plan.preview.notices.push(format!(
                ui_text!("backend.keepNonModFilesOrFolders"),
                other = other
            ));
        }

        check_compatibility(
            &instance,
            &checked,
            &after.into_values().collect::<Vec<_>>(),
            &mut plan.preview,
            OnlineStore::open(&self.paths).ok().as_ref(),
            &plan.dependency_only,
        );
        Ok(())
    }

    pub fn execute(&self, id: &str, force_compatibility: bool) -> Result<LibraryOutcome> {
        self.execute_inner(id, force_compatibility, None, None)
    }
    pub fn deleting_instance(&self) -> bool {
        self.executor.deleting_instance()
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn execute_test_failure(&self, id: &str, after: usize) -> Result<LibraryOutcome> {
        self.execute_inner(id, true, Some(after), None)
    }
    fn execute_inner(
        &self,
        id: &str,
        force: bool,
        fault: Option<usize>,
        cancel: Option<&AtomicBool>,
    ) -> Result<LibraryOutcome> {
        let mut result = self.executor.execute(self, id, force, fault, cancel)?;
        result.ui = crate::domain::UiMessage::describe(&result.message);
        Ok(result)
    }
    pub(crate) fn discard_prepared(&self, id: &str) -> Result<()> {
        self.executor.discard(id)
    }
    pub fn residuals(&self) -> Result<Vec<String>> {
        let mut paths: Vec<_> = fs::read_dir(self.paths.data_root().join("staging"))?
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("v1-"))
            .map(|e| display(&e.path()))
            .collect();
        let packs = self.paths.data_root().join("pack-staging");
        if packs.try_exists()? {
            platform::directory_guard(&packs)?;
            paths.extend(
                fs::read_dir(packs)?
                    .take(1000)
                    .filter_map(std::result::Result::ok)
                    .filter(|e| e.path().extension().is_some_and(|s| s == "json"))
                    .map(|e| display(&e.path())),
            );
        }
        Ok(paths)
    }
}

fn bounded(values: Vec<String>) -> Result<Vec<String>> {
    if values.len() > 10000 || values.iter().any(|v| v.len() > 32768) {
        return Err(rule(ui_text!("errors.requestExceedsProcessingLimit")));
    }
    Ok(values
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}
fn shared_notice(state: &LibraryCatalog, instance: &ManagedInstance, notices: &mut Vec<String>) {
    let Ok(root) = GameDirectory::open(Path::new(&instance.mods_directory)) else {
        return;
    };
    for other in &state.instances {
        if other.id != instance.id
            && GameDirectory::open(Path::new(&other.mods_directory))
                .is_ok_and(|v| v.identity == root.identity)
        {
            notices.push(format!(
                ui_text!("backend.sharedModsFolderThisAlsoAffectsInstance"),
                name = other.name
            ));
        }
    }
}
fn affected_groups(plan: &mut Plan, id: &str) {
    for g in &plan.next.groups {
        if g.entries.iter().any(|e| e.file_id == id) {
            plan.preview.notices.push(format!(
                ui_text!("backend.affectedModGroup"),
                group = g.name
            ));
        }
    }
}
fn capture_root(plan: &mut Plan, path: &Path) -> Result<()> {
    if !path.exists() {
        return capture_root(
            plan,
            path.parent()
                .ok_or_else(|| rule(ui_text!("errors.folderNotFound")))?,
        );
    }
    let root = GameDirectory::open(path)?;
    plan.roots.insert(root.path().to_owned(), root.identity);
    Ok(())
}
fn change(plan: &mut Plan, path: PathBuf, source: Option<PathBuf>) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| rule(ui_text!("errors.invalidTargetPath")))?;
    capture_root(plan, parent)?;
    let before = if let Some(hash) = plan.checks.get(&path) {
        hash.clone()
    } else {
        hash_if_exists(&path)?
    };
    let after = if let Some(source) = &source {
        if let Some(hash) = plan.checks.get(source) {
            hash.clone()
        } else {
            hash_if_exists(source)?
        }
    } else {
        None
    };
    if let Some(source) = &source {
        if after.is_none() {
            return Err(rule(ui_text!("errors.sourceFileNotFound")));
        }
        plan.checks.insert(source.clone(), after.clone());
    }
    if before == after {
        plan.checks.insert(path, before);
        return Ok(());
    }
    if after.is_some() {
        schedule_directory(plan, parent)?;
    }
    if plan.changes.iter().any(|c| c.path == path) {
        return Err(rule(ui_text!("errors.cannotEditOnePathTwiceInOne")));
    }
    plan.preview.changes.push(format!(
        "{} {}",
        if after.is_none() {
            ui_text!("backend.remove")
        } else if before.is_none() {
            ui_text!("backend.add")
        } else {
            ui_text!("backend.replace")
        },
        display(&path)
    ));
    plan.changes.push(Change {
        path,
        source,
        before,
        after,
    });
    Ok(())
}
fn schedule_directory(plan: &mut Plan, directory: &Path) -> Result<()> {
    if directory.exists()
        || plan
            .directories
            .iter()
            .any(|path| roots::directory_key(path) == roots::directory_key(directory))
    {
        return Ok(());
    }
    let parent = directory
        .parent()
        .ok_or_else(|| rule(ui_text!("errors.parentPathNotFound")))?;
    schedule_directory(plan, parent)?;
    capture_root(plan, parent)?;
    plan.directories.push(directory.to_owned());
    Ok(())
}
fn copy_checked(source: &Path, target: &Path, expected: Option<&str>) -> Result<()> {
    // 只读来源也可以导入；临时副本不继承来源的只读属性。
    let mut input = scan::open_read(source)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    std::io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    drop(output);
    if hash_if_exists(target)?.as_deref() != expected {
        return Err(rule(ui_text!("errors.stagingVerificationFailed")));
    }
    Ok(())
}
fn install(path: &Path, source: Option<PathBuf>) -> Result<()> {
    if let Some(source) = source {
        let parent = path
            .parent()
            .ok_or_else(|| rule(ui_text!("errors.invalidTargetPath")))?;
        let staged = tempfile::NamedTempFile::new_in(parent)?;
        fs::copy(source, staged.path())?;
        staged.as_file().sync_all()?;
        let staged = staged.into_temp_path();
        if path.exists() {
            platform::replace(path, &staged)?;
        } else {
            platform::install_new(path, &staged)?;
        }
    } else if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn check_compatibility(
    instance: &ManagedInstance,
    selected: &[InstanceFile],
    available: &[InstanceFile],
    preview: &mut LibraryPreview,
    online: Option<&OnlineStore>,
    dependency_only: &BTreeSet<String>,
) {
    for file in selected.iter().filter(|f| f.enabled) {
        let info = online.and_then(|s| s.info(&file.sha256));
        let assessment = crate::application::compatibility_policy::assess_environment(
            &file.mods,
            &instance.environment,
            info.as_ref(),
        );
        preview.compatibility.extend(
            assessment
                .reasons
                .into_iter()
                .map(|reason| format!("{}：{}", file.name, reason)),
        );
        if file.mods.is_empty() {
            preview.notices.push(format!(
                ui_text!("errors.unknownMetadataChecksLimited"),
                file = file.name
            ));
        }
    }
    let (missing, notices) = crate::application::compatibility_policy::direct_dependencies(
        selected,
        available,
        instance.environment.side,
        dependency_only,
    );
    preview.compatibility.extend(missing);
    preview.notices.extend(notices);
    preview.compatibility.sort();
    preview.compatibility.dedup();
    preview.notices.sort();
    preview.notices.dedup();
}
