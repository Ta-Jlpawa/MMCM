//! 实例数据的短期迁移会话；目录整项替换，不读取模组声明或转换数据格式。
use super::{
    library::LibraryService,
    library_error::{Result, display, rule},
};
use crate::storage::catalog::{MigrationRecordTargets, location};
use crate::{
    domain::*,
    storage::{GameDirectory, platform},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct MigrationService {
    store: crate::storage::catalog::CatalogStore,
    paths: crate::storage::PortablePaths,
    state: Arc<Mutex<State>>,
    active: Arc<AtomicBool>,
    executing: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<MigrationProgress>>,
}
#[derive(Default)]
struct State {
    discovery: Option<Discovery>,
    plan: Option<Plan>,
}
struct Discovery {
    view: MigrationDiscovery,
    source_id: String,
    mode: MigrationRoot,
    root: GameDirectory,
    specs: BTreeMap<String, Spec>,
    inventories: BTreeMap<PathBuf, CachedInventory>,
    locations: BTreeMap<String, (PathBuf, Option<PathBuf>)>,
    created: Instant,
}
#[derive(Clone)]
struct Spec {
    category: String,
    paths: Vec<PathBuf>,
}
struct Plan {
    named_items: Vec<String>,
    view: MigrationPreview,
    request: MigrationRequest,
    source_id: String,
    source_mode: MigrationRoot,
    source: GameDirectory,
    target: GameDirectory,
    units: Vec<Unit>,
    created: Instant,
}
#[derive(Clone)]
struct Unit {
    relative: PathBuf,
    source: Inventory,
    target: Inventory,
}
type Inventory = BTreeMap<PathBuf, Stamp>;
struct CachedInventory {
    contents: Inventory,
    bytes: u64,
    files: u32,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    directory: bool,
    bytes: u64,
    modified: u128,
    identity: String,
}
struct Active(Arc<AtomicBool>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl MigrationService {
    pub fn new(library: LibraryService) -> Self {
        Self {
            store: library.catalog_store(),
            paths: library.data_paths(),
            state: Arc::default(),
            active: Arc::default(),
            executing: Arc::default(),
            cancel: Arc::default(),
            progress: Arc::default(),
        }
    }
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn blocks_exit(&self) -> bool {
        self.executing.load(Ordering::Acquire)
    }
    fn begin(&self, phase: &str) -> Result<Active> {
        self.active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                super::library_error::LibraryError::Rejected(CommandError::new(
                    "busy",
                    ui_text!("errors.anotherTransferIsRunning"),
                ))
            })?;
        self.cancel.store(false, Ordering::Release);
        *self.progress.lock().unwrap() = MigrationProgress {
            active: true,
            phase: phase.into(),
            ..Default::default()
        };
        Ok(Active(self.active.clone()))
    }
    pub fn progress(&self) -> MigrationProgress {
        let mut p = self.progress.lock().unwrap().clone();
        p.active = self.active();
        p.ui = crate::domain::UiMessage::describe(&p.phase);
        p
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn release(&self, id: &str) -> Result<()> {
        if self.active() {
            return Err(super::library_error::LibraryError::Rejected(
                CommandError::new(
                    "busy",
                    ui_text!("errors.cancelTransferAndWaitForRollbackFirst"),
                ),
            ));
        }
        let mut state = self.state.lock().unwrap();
        if state.discovery.as_ref().is_some_and(|d| d.view.id == id) {
            state.discovery = None;
            state.plan = None;
        }
        Ok(())
    }
    pub fn discover(&self, source_id: &str, mode: MigrationRoot) -> Result<MigrationDiscovery> {
        let _active = self.begin(ui_text!("progress.discoveringTransferItems"))?;
        let catalog = self.store.directories()?;
        let root = location(&catalog, source_id, mode)?;
        // 会话仅缓存实例路径，不保留完整模组库；正式准备仍读取最新登记信息。
        let roots = catalog
            .game_roots
            .iter()
            .flat_map(|r| r.instance_ids.iter().map(move |id| (id, &r.directory)))
            .collect::<BTreeMap<_, _>>();
        let locations = catalog
            .instances
            .iter()
            .map(|i| {
                (
                    i.id.clone(),
                    (
                        PathBuf::from(&i.directory),
                        roots.get(&i.id).map(|p| PathBuf::from(*p)),
                    ),
                )
            })
            .collect();
        let mut d = Discovery {
            view: MigrationDiscovery {
                id: super::library_error::uid(),
                directory: display(root.path()),
                items: vec![],
                notices: vec![],
            },
            source_id: source_id.into(),
            mode,
            root,
            specs: BTreeMap::new(),
            inventories: BTreeMap::new(),
            locations,
            created: Instant::now(),
        };
        for (category, name, relative) in [
            (
                "settings",
                ui_text!("backend.minecraftSettings"),
                "options.txt",
            ),
            ("servers", ui_text!("backend.serverList"), "servers.dat"),
        ] {
            add(&mut d, category, name, vec![relative.into()], false)?;
        }
        for (category, folder) in [
            ("resources", "resourcepacks"),
            ("shaders", "shaderpacks"),
            ("saves", "saves"),
        ] {
            match children(d.root.path(), Path::new(folder)) {
                Ok(paths) => {
                    for p in paths {
                        let full = d.root.path().join(&p);
                        let metadata = fs::symlink_metadata(&full)?;
                        let valid = if category == "saves" {
                            metadata.is_dir() && full.join("level.dat").is_file()
                        } else {
                            metadata.is_dir()
                                || p.extension().is_some_and(|v| v.eq_ignore_ascii_case("zip"))
                        };
                        if valid {
                            let name = p.file_name().unwrap().to_string_lossy().into_owned();
                            let mut paths = vec![p.clone()];
                            if category == "shaders" {
                                paths.push(PathBuf::from(format!("{}.txt", p.to_string_lossy())));
                            }
                            add(&mut d, category, &name, paths, true)?;
                        }
                    }
                }
                Err(e) => d.view.notices.push(format!("{folder}：{e}")),
            }
        }
        add(
            &mut d,
            "dh",
            ui_text!("backend.allDistantHorizonsData"),
            vec![],
            true,
        )?;
        add(
            &mut d,
            "xaero",
            ui_text!("backend.allXaeroMapsAndWaypoints"),
            vec![],
            true,
        )?;
        let view = d.view.clone();
        *self.state.lock().unwrap() = State {
            discovery: Some(d),
            plan: None,
        };
        Ok(view)
    }
    pub fn prepare(&self, request: MigrationRequest) -> Result<MigrationPreview> {
        self.preview(request, true)
    }
    pub fn estimate(&self, request: MigrationRequest) -> Result<MigrationEstimate> {
        let view = self.preview(request, false)?;
        Ok(MigrationEstimate {
            bytes: view.bytes,
            files: view.files,
            skipped: view.skipped,
        })
    }
    fn preview(&self, request: MigrationRequest, prepare: bool) -> Result<MigrationPreview> {
        let _active = self.begin(ui_text!("progress.calculatingSelectionSize"))?;
        let mut state = self.state.lock().unwrap();
        state.plan = None;
        let d = state
            .discovery
            .as_mut()
            .filter(|d| d.view.id == request.discovery_id && d.created.elapsed().as_secs() < 3600)
            .ok_or_else(|| {
                super::library_error::LibraryError::Rejected(CommandError::new(
                    "stalePlan",
                    ui_text!("errors.selectionExpiredReopenTheWindow"),
                ))
            })?;
        let (source, target) = if prepare {
            let catalog = self.store.directories()?;
            (
                location(&catalog, &d.source_id, d.mode)?,
                location(&catalog, &request.target_id, request.target_root)?,
            )
        } else {
            let (instance, game_root) = d.locations.get(&request.target_id).ok_or_else(|| {
                rule(ui_text!(
                    "errors.destinationMissingFromCurrentSessionRescan"
                ))
            })?;
            let target_path = match request.target_root {
                MigrationRoot::Instance => instance,
                MigrationRoot::GameRoot => game_root
                    .as_ref()
                    .ok_or_else(|| rule(ui_text!("errors.instanceHasNoGameRoot")))?,
            };
            (
                GameDirectory::open(d.root.path())?,
                GameDirectory::open(target_path)?,
            )
        };
        if source.identity != d.root.identity {
            return Err(super::library_error::LibraryError::Rejected(
                CommandError::new(
                    "sourceChanged",
                    ui_text!("errors.sourceFolderChangedRescan"),
                ),
            ));
        }
        if target.identity == source.identity {
            return Err(rule(ui_text!("errors.sourceAndTargetShareAPhysicalData")));
        }
        let mut paths = BTreeSet::new();
        let mut names = vec![];
        let mut named_items = vec![];
        let mut skipped = vec![];
        let mut dh = false;
        for id in request.item_ids.iter().collect::<BTreeSet<_>>() {
            let spec = d
                .specs
                .get(id)
                .ok_or_else(|| rule(ui_text!("errors.unknownItemSelected")))?;
            let item = d.view.items.iter().find(|i| &i.id == id).unwrap();
            if let Some(error) = &item.error {
                return Err(rule(error));
            }
            // 用户的存档名和资源包名即使恰好与提示文案相同，也不应翻译。
            if matches!(
                spec.category.as_str(),
                "settings" | "servers" | "dh" | "xaero"
            ) {
                named_items.push(item.name.clone());
            }
            names.push(item.name.clone());
            if spec.category == "dh" {
                dh = true;
            } else if spec.category == "xaero" {
                for folder in [
                    "XaeroWaypoints",
                    "XaeroWorldMap",
                    "xaero/minimap",
                    "xaero/world-map",
                ] {
                    paths.extend(children(source.path(), Path::new(folder))?);
                }
            } else {
                if !source.path().join(&spec.paths[0]).exists() {
                    return Err(rule(ui_text!("errors.sourceItemDisappearedRescan")));
                }
                paths.extend(spec.paths.clone());
            }
        }
        if dh {
            paths.extend(children(
                source.path(),
                Path::new("Distant_Horizons_server_data"),
            )?);
            for db in dh_databases(source.path())? {
                let world = db.components().take(2).collect::<PathBuf>();
                if paths.contains(&world) {
                    continue;
                }
                if !target.path().join(&world).join("level.dat").is_file() {
                    skipped.push(format!(
                        ui_text!("errors.noMatchingWorldKeepingSourceDHData"),
                        world = world.display()
                    ));
                    continue;
                }
                for suffix in ["", "-wal", "-shm", "-journal"] {
                    paths.insert(PathBuf::from(format!("{}{suffix}", db.to_string_lossy())));
                }
            }
        }
        skipped.sort();
        skipped.dedup();
        let paths = paths
            .iter()
            .filter(|p| !p.ancestors().skip(1).any(|parent| paths.contains(parent)))
            .cloned()
            .collect::<Vec<_>>();
        let mut units = vec![];
        let mut conflicts = vec![];
        let mut bytes = 0;
        let mut files = 0;
        for relative in paths {
            check_cancel(&self.cancel)?;
            let a = source.path().join(&relative);
            let b = target.path().join(&relative);
            if comparison_path(&a).starts_with(comparison_path(&b))
                || comparison_path(&b).starts_with(comparison_path(&a))
            {
                return Err(rule(ui_text!("errors.sourceAndTargetPathsOverlap")));
            }
            let cached = match d.inventories.entry(relative.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let contents = snapshot(&source, &relative, &self.cancel)?;
                    entry.insert(CachedInventory {
                        bytes: contents.values().map(|s| s.bytes).sum(),
                        files: contents.values().filter(|s| !s.directory).count() as u32,
                        contents,
                    })
                }
            };
            bytes += cached.bytes;
            files += cached.files;
            // 勾选阶段只统计来源，不遍历目标、不克隆文件清单或创建可执行计划。
            if !prepare {
                continue;
            }
            let before = snapshot(&target, &relative, &self.cancel)?;
            let contents = cached.contents.clone();
            // 缺失附属文件仍作为删除目标旧设置的成组操作。
            if contents.is_empty() && before.is_empty() {
                continue;
            }
            if !before.is_empty() {
                conflicts.push(display(&b));
            }
            units.push(Unit {
                relative,
                source: contents,
                target: before,
            });
        }
        let source_paths = units
            .iter()
            .map(|u| comparison_path(&source.path().join(&u.relative)))
            .collect::<BTreeSet<_>>();
        let target_paths = units
            .iter()
            .map(|u| comparison_path(&target.path().join(&u.relative)))
            .collect::<BTreeSet<_>>();
        if source_paths
            .iter()
            .any(|p| p.ancestors().any(|a| target_paths.contains(a)))
            || target_paths
                .iter()
                .any(|p| p.ancestors().any(|a| source_paths.contains(a)))
        {
            return Err(rule(ui_text!("errors.selectedSourceAndTargetItemsOverlap")));
        }
        let view = MigrationPreview {
            id: if prepare {
                super::library_error::uid()
            } else {
                String::new()
            },
            source: display(source.path()),
            target: display(target.path()),
            conflicts,
            skipped,
            items: names,
            bytes: bytes.to_string(),
            files,
        };
        if prepare {
            state.plan = Some(Plan {
                named_items,
                view: view.clone(),
                request,
                source_id: d.source_id.clone(),
                source_mode: d.mode,
                source,
                target,
                units,
                created: Instant::now(),
            });
        }
        Ok(view)
    }
    pub fn execute(&self, id: &str, replace: bool) -> Result<MigrationOutcome> {
        let result = self.execute_inner(id, replace, None);
        // 失败后允许保留选择重新检查，避免继续复用已经过期的目录清单。
        if !result.as_ref().is_ok_and(|outcome| outcome.success)
            && let Some(discovery) = self.state.lock().unwrap().discovery.as_mut()
        {
            discovery.inventories.clear();
        }
        result
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn execute_test_failure(&self, id: &str, after: usize) -> Result<MigrationOutcome> {
        self.execute_inner(id, true, Some(after))
    }
    fn execute_inner(
        &self,
        id: &str,
        replace: bool,
        fault: Option<usize>,
    ) -> Result<MigrationOutcome> {
        let _active = self.begin(ui_text!("progress.preparingToCopy"))?;
        self.executing.store(true, Ordering::Release);
        let _executing = Active(self.executing.clone());
        let plan = self
            .state
            .lock()
            .unwrap()
            .plan
            .take()
            .filter(|p| p.view.id == id && p.created.elapsed().as_secs() < 600)
            .ok_or_else(|| {
                super::library_error::LibraryError::Rejected(CommandError::new(
                    "stalePlan",
                    ui_text!("errors.transferPlanExpiredRecheck"),
                ))
            })?;
        if !replace && !plan.view.conflicts.is_empty() {
            return Err(rule(ui_text!(
                "errors.conflictsRequireReplacementConfirmation"
            )));
        }
        if plan.units.is_empty() {
            return Ok(MigrationOutcome {
                scope: ChangeScope::default(),
                success: true,
                message: ui_text!("errors.nothingToTransferNoFilesChanged").into(),
                skipped: plan.view.skipped,
                residuals: vec![],
            });
        }
        let mut identities = vec![plan.source.identity.clone(), plan.target.identity.clone()];
        identities.sort();
        identities.dedup();
        let _leases = identities
            .iter()
            .map(|id| platform::DirectoryMutex::acquire("Instance", id))
            .collect::<std::io::Result<Vec<_>>>()?;
        let _source_guard = platform::directory_guard(plan.source.path())?;
        let _target_guard = platform::directory_guard(plan.target.path())?;
        self.validate_roots(&plan)?;
        for u in &plan.units {
            verify(&plan.source, &u.relative, &u.source, &self.cancel)?;
            verify(&plan.target, &u.relative, &u.target, &self.cancel)?;
        }
        let needed = plan.view.bytes.parse::<u64>().unwrap_or(0);
        if fault == Some(usize::MAX)
            || platform::available_space(plan.target.path())? < needed.saturating_add(1024 * 1024)
        {
            return Err(super::library_error::LibraryError::Rejected(
                CommandError::new(
                    "insufficientSpace",
                    ui_text!("errors.insufficientTargetSpaceNoFilesChanged"),
                ),
            ));
        }
        let target_stage = plan
            .target
            .path()
            .join(format!(".mmcm-migration-{}", plan.view.id));
        let source_stage = plan
            .source
            .path()
            .join(format!(".mmcm-migration-{}", plan.view.id));
        let journal = self
            .paths
            .data_root()
            .join("staging")
            .join(format!("v1-migration-{}", plan.view.id));
        fs::create_dir(&journal)?;
        let mut changes: Vec<Applied> = vec![];
        let mut parents = vec![];
        let mut guards = vec![];
        let total = plan.units.len() as u32;
        *self.progress.lock().unwrap() = MigrationProgress {
            active: true,
            ui: None,
            phase: ui_text!("progress.copyingAndVerifying").into(),
            bytes: "0".into(),
            total_bytes: needed.to_string(),
            completed: 0,
            total,
        };
        let mut scope = ChangeScope::default();
        let run = (|| -> Result<()> {
            fs::create_dir(&target_stage)?;
            if plan.request.mode == MigrationMode::Move {
                fs::create_dir(&source_stage)?;
            }
            write_journal(&journal, &plan, &changes, ui_text!("progress.preparing"))?;
            // 数据库和其日志的读取句柄在整个复制阶段保持打开，拒绝并发写入。
            let mut readers = BTreeMap::new();
            let mut reader_budget = crate::storage::diagnostics::MigrationReaders::default();
            for (n, u) in plan.units.iter().enumerate() {
                for (rel, stamp) in &u.source {
                    if !stamp.directory {
                        readers.insert(
                            (n, rel.clone()),
                            open_stable(&at(&plan.source.path().join(&u.relative), rel))?,
                        );
                        reader_budget.opened();
                    }
                }
            }
            for (n, u) in plan.units.iter().enumerate() {
                check_cancel(&self.cancel)?;
                let stage = target_stage.join(format!("new-{n}"));
                for (relative, stamp) in &u.source {
                    let path = at(&stage, relative);
                    if stamp.directory {
                        fs::create_dir_all(&path)?;
                    } else {
                        if let Some(parent) = path.parent() {
                            fs::create_dir_all(parent)?;
                        }
                        let file = readers.get_mut(&(n, relative.clone())).unwrap();
                        let expected = copy_stream(file, &path, &self.cancel, |count| {
                            let mut p = self.progress.lock().unwrap();
                            p.bytes = (p.bytes.parse::<u64>().unwrap_or(0) + count).to_string();
                        })?;
                        if hash_stream(&path, &self.cancel)? != expected {
                            return Err(rule(ui_text!("errors.copyVerificationFailed")));
                        }
                    }
                }
                verify(&plan.source, &u.relative, &u.source, &self.cancel)?;
                self.progress.lock().unwrap().completed = (n + 1) as u32;
            }
            for u in &plan.units {
                verify(&plan.source, &u.relative, &u.source, &self.cancel)?;
                verify(&plan.target, &u.relative, &u.target, &self.cancel)?;
            }
            self.validate_roots(&plan)?;
            // 释放文件读取锁后才进行目录改名；父目录保护保持到提交结束。
            drop(readers);
            drop(reader_budget);
            self.progress.lock().unwrap().phase = ui_text!("progress.applyingChanges").into();
            for (n, u) in plan.units.iter().enumerate() {
                check_cancel(&self.cancel)?;
                if fault == Some(n) {
                    return Err(rule("测试注入提交失败"));
                }
                verify(&plan.source, &u.relative, &u.source, &self.cancel)?;
                verify(&plan.target, &u.relative, &u.target, &self.cancel)?;
                guards.extend(parent_guards(
                    plan.target.path(),
                    &u.relative,
                    true,
                    &mut parents,
                )?);
                guards.extend(parent_guards(
                    plan.source.path(),
                    &u.relative,
                    false,
                    &mut vec![],
                )?);
                let installed =
                    snapshot_path(&target_stage.join(format!("new-{n}")), &self.cancel)?;
                changes.push(Applied {
                    index: n,
                    old: false,
                    new: false,
                    moved: false,
                    installed,
                });
                write_journal(&journal, &plan, &changes, ui_text!("errors.beforeCommit"))?;
                let c = changes.last_mut().unwrap();
                if !u.target.is_empty() {
                    fs::rename(
                        plan.target.path().join(&u.relative),
                        target_stage.join(format!("old-{n}")),
                    )?;
                    c.old = true;
                }
                if !u.source.is_empty() {
                    platform::install_new(
                        &plan.target.path().join(&u.relative),
                        &target_stage.join(format!("new-{n}")),
                    )?;
                    c.new = true;
                }
                write_journal(&journal, &plan, &changes, ui_text!("errors.targetUpdated"))?;
                if fault == Some(usize::MAX - 1) {
                    let destination = plan.target.path().join(&u.relative);
                    fs::write(
                        if destination.is_dir() {
                            destination.join("external-change")
                        } else {
                            destination
                        },
                        ui_text!("errors.externalChanges"),
                    )?;
                    return Err(rule("测试注入回退冲突"));
                }
            }
            if plan.request.mode == MigrationMode::Move {
                self.progress.lock().unwrap().phase = ui_text!("progress.removingOriginals").into();
                for c in &mut changes {
                    check_cancel(&self.cancel)?;
                    let u = &plan.units[c.index];
                    if !u.source.is_empty() {
                        verify(&plan.source, &u.relative, &u.source, &self.cancel)?;
                        fs::rename(
                            plan.source.path().join(&u.relative),
                            source_stage.join(c.index.to_string()),
                        )?;
                        c.moved = true;
                    }
                    if fault == Some(plan.units.len()) {
                        return Err(rule("测试注入来源移除失败"));
                    }
                }
                write_journal(
                    &journal,
                    &plan,
                    &changes,
                    ui_text!("errors.originalsRetained"),
                )?;
            }
            check_cancel(&self.cancel)?;
            scope = self.save_record(&plan)?;
            Ok(())
        })();
        if let Err(error) = run {
            self.progress.lock().unwrap().phase = ui_text!("progress.rollingBack").into();
            let mut failures = vec![];
            for c in changes.iter().rev() {
                let u = &plan.units[c.index];
                let src = plan.source.path().join(&u.relative);
                let dst = plan.target.path().join(&u.relative);
                let restore = (|| -> Result<()> {
                    if c.moved {
                        if src.exists() {
                            return Err(rule(ui_text!("errors.sourceLocationCreatedExternally")));
                        }
                        fs::rename(source_stage.join(c.index.to_string()), &src)?;
                    }
                    if c.new {
                        if snapshot_path(&dst, &AtomicBool::new(false))? != c.installed {
                            return Err(rule(ui_text!(
                                "errors.targetChangedExternallyRecoveryFilesRetained"
                            )));
                        }
                        remove(&dst)?;
                    }
                    if c.old {
                        if dst.exists() {
                            return Err(rule(ui_text!("errors.targetLocationCreatedExternally")));
                        }
                        fs::rename(target_stage.join(format!("old-{}", c.index)), &dst)?;
                    }
                    Ok(())
                })();
                if let Err(e) = restore {
                    failures.push(format!("{}：{e}", display(&dst)));
                }
            }
            drop(guards);
            if failures.is_empty() {
                for p in parents.iter().rev() {
                    let _ = fs::remove_dir(p);
                }
                let residuals = cleanup(&[&target_stage, &source_stage, &journal]);
                return Ok(MigrationOutcome {
                    scope: ChangeScope::default(),
                    success: false,
                    message: format!(ui_text!("errors.transferRolledBack"), error = error),
                    skipped: plan.view.skipped,
                    residuals,
                });
            }
            let message = format!(
                ui_text!("errors.transferFailedSomeChangesRemainN"),
                error = error,
                details = failures.join("\n")
            );
            let _ = fs::write(journal.join("failure.txt"), &message);
            return Ok(MigrationOutcome {
                scope: ChangeScope {
                    conservative: true,
                    ..Default::default()
                },
                success: false,
                message,
                skipped: plan.view.skipped,
                residuals: vec![
                    display(&journal),
                    display(&target_stage),
                    display(&source_stage),
                ],
            });
        }
        let _ = write_journal(&journal, &plan, &changes, ui_text!("progress.done"));
        let residuals = cleanup(&[&target_stage, &source_stage, &journal]);
        Ok(MigrationOutcome {
            scope,
            success: true,
            message: if residuals.is_empty() {
                ui_text!("backend.transferComplete").into()
            } else {
                ui_text!("backend.transferCompleteTemporaryFilesRemainAtThe").into()
            },
            skipped: plan.view.skipped,
            residuals,
        })
    }
    fn validate_roots(&self, p: &Plan) -> Result<()> {
        let c = self.store.directories()?;
        if location(&c, &p.source_id, p.source_mode)?.identity != p.source.identity
            || location(&c, &p.request.target_id, p.request.target_root)?.identity
                != p.target.identity
        {
            return Err(rule(ui_text!("errors.instanceOrDataFolderChangedRecheck")));
        }
        Ok(())
    }
    fn save_record(&self, p: &Plan) -> Result<ChangeScope> {
        let summary = MigrationSummary {
            mode: if p.request.mode == MigrationMode::Copy {
                "copy"
            } else {
                "move"
            }
            .into(),
            source: p.view.source.clone(),
            target: p.view.target.clone(),
            items: p.view.items.clone(),
            replaced: p.view.conflicts.clone(),
            skipped: p.view.skipped.clone(),
            bytes: p.view.bytes.clone(),
        };
        let record = AppendRecord {
            messages: crate::domain::UiMessage::list(p.named_items.iter().chain(&summary.skipped)),
            id: p.view.id.clone(),
            completed_at: crate::application::online_store::now(),
            kind: "migration".into(),
            changes: vec![],
            notes: vec![],
            migration: Some(summary),
        };
        Ok(self.store.record_migration(
            &MigrationRecordTargets {
                source_id: p.source_id.clone(),
                source_mode: p.source_mode,
                source_identity: p.source.identity.clone(),
                target_id: p.request.target_id.clone(),
                target_mode: p.request.target_root,
                target_identity: p.target.identity.clone(),
                moving: p.request.mode == MigrationMode::Move,
            },
            record,
        )?)
    }
}

fn add(
    d: &mut Discovery,
    category: &str,
    name: &str,
    paths: Vec<PathBuf>,
    always: bool,
) -> Result<()> {
    if !always && !d.root.path().join(&paths[0]).exists() {
        return Ok(());
    }
    let id = super::library_error::uid();
    let error = paths.iter().find_map(|p| {
        parent_guards(d.root.path(), p, false, &mut vec![])
            .err()
            .map(|e| e.to_string())
    });
    d.specs.insert(
        id.clone(),
        Spec {
            category: category.into(),
            paths,
        },
    );
    d.view.items.push(MigrationItem {
        id,
        category: category.into(),
        name: name.into(),
        error,
    });
    Ok(())
}
fn children(root: &Path, relative: &Path) -> Result<Vec<PathBuf>> {
    let _guards = parent_guards(root, &relative.join("child"), false, &mut vec![])?;
    match fs::read_dir(root.join(relative)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
        Ok(entries) => {
            let mut result = vec![];
            for entry in entries {
                let entry = entry?;
                result.push(relative.join(entry.file_name()));
                if result.len() > 100000 {
                    return Err(rule(ui_text!("errors.tooManyFolderEntries")));
                }
            }
            result.sort();
            Ok(result)
        }
    }
}
fn dh_databases(root: &Path) -> Result<Vec<PathBuf>> {
    let mut result = vec![];
    for world in children(root, Path::new("saves"))? {
        if !root.join(&world).join("level.dat").is_file() {
            continue;
        }
        let mut dimensions = vec![world.clone()];
        for p in children(root, &world)? {
            if root.join(&p).is_dir() {
                dimensions.push(p);
            }
        }
        for namespace in children(root, &world.join("dimensions"))? {
            if root.join(&namespace).is_dir() {
                for dim in children(root, &namespace)? {
                    if root.join(&dim).is_dir() {
                        dimensions.push(dim);
                    }
                }
            }
        }
        for dim in dimensions {
            let p = dim.join("data/DistantHorizons.sqlite");
            if root.join(&p).is_file() {
                result.push(p);
            }
        }
    }
    Ok(result)
}
fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(super::library_error::LibraryError::Rejected(
            CommandError::new("cancelled", ui_text!("errors.operationCancelled")),
        ))
    } else {
        Ok(())
    }
}
fn open_stable(path: &Path) -> Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(1).custom_flags(0x00200000);
    }
    let f = o.open(path)?;
    if !platform::regular_file(&f)? {
        return Err(rule(ui_text!("errors.cannotTransferLinksOrSharedFiles")));
    }
    Ok(f)
}
fn parent_guards(
    root: &Path,
    relative: &Path,
    create: bool,
    created: &mut Vec<PathBuf>,
) -> Result<Vec<File>> {
    crate::storage::game_paths::validate_relative(relative)?;
    let mut result = vec![platform::directory_guard(root)?];
    let mut path = root.to_owned();
    let parts = relative.components().collect::<Vec<_>>();
    for part in parts.iter().take(parts.len() - 1) {
        path.push(part.as_os_str());
        if !path.exists() {
            if !create {
                break;
            }
            fs::create_dir(&path)?;
            created.push(path.clone());
        }
        result.push(platform::directory_guard(&path)?);
    }
    Ok(result)
}
fn snapshot(root: &GameDirectory, relative: &Path, cancel: &AtomicBool) -> Result<Inventory> {
    let _guards = parent_guards(root.path(), relative, false, &mut vec![])?;
    snapshot_path(&root.path().join(relative), cancel)
}
fn snapshot_path(path: &Path, cancel: &AtomicBool) -> Result<Inventory> {
    let mut result = BTreeMap::new();
    let mut queue = vec![PathBuf::new()];
    while let Some(rel) = queue.pop() {
        check_cancel(cancel)?;
        let p = at(path, &rel);
        let m = match fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && rel.as_os_str().is_empty() => {
                return Ok(result);
            }
            Err(e) => return Err(e.into()),
        };
        if m.file_type().is_symlink() {
            return Err(rule(ui_text!("errors.cannotTransferSymbolicLinks")));
        }
        let handle = if m.is_dir() {
            platform::directory_guard(&p)?
        } else {
            open_stable(&p)?
        };
        let stamp = Stamp {
            directory: m.is_dir(),
            bytes: if m.is_dir() { 0 } else { m.len() },
            modified: m
                .modified()?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            identity: platform::identity(&handle)?,
        };
        if m.is_dir() {
            for e in fs::read_dir(&p)? {
                queue.push(rel.join(e?.file_name()));
            }
        }
        result.insert(rel, stamp);
        if result.len() + queue.len() > 1_000_000 {
            return Err(rule(ui_text!("errors.tooManyFilesToTransfer")));
        }
    }
    Ok(result)
}
fn verify(
    root: &GameDirectory,
    relative: &Path,
    expected: &Inventory,
    cancel: &AtomicBool,
) -> Result<()> {
    if snapshot(root, relative, cancel)? != *expected {
        return Err(rule(&format!(
            ui_text!("errors.fileChangedRecheck"),
            path = display(&root.path().join(relative))
        )));
    }
    Ok(())
}
fn at(base: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        base.to_owned()
    } else {
        base.join(relative)
    }
}
fn comparison_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}
fn copy_stream(
    input: &mut File,
    target: &Path,
    cancel: &AtomicBool,
    mut advance: impl FnMut(u64),
) -> Result<String> {
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    let mut buffer = vec![0; 1024 * 1024];
    let mut hash = Sha256::new();
    loop {
        check_cancel(cancel)?;
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        advance(n as u64);
    }
    out.sync_all()?;
    Ok(format!("{:x}", hash.finalize()))
}
fn hash_stream(path: &Path, cancel: &AtomicBool) -> Result<String> {
    let mut f = open_stable(path)?;
    let mut b = vec![0; 1024 * 1024];
    let mut h = Sha256::new();
    loop {
        check_cancel(cancel)?;
        let n = f.read(&mut b)?;
        if n == 0 {
            break;
        }
        h.update(&b[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
fn remove(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
fn cleanup(paths: &[&Path]) -> Vec<String> {
    let mut failures = vec![];
    for (n, p) in paths.iter().enumerate() {
        if n == paths.len() - 1 && !failures.is_empty() {
            failures.push(display(p));
            break;
        }
        if let Err(e) = remove(p) {
            failures.push(format!("{}：{e}", display(p)));
        }
    }
    failures
}
#[derive(Serialize)]
struct Applied {
    index: usize,
    old: bool,
    new: bool,
    moved: bool,
    #[serde(skip_serializing)]
    installed: Inventory,
}
fn write_journal(dir: &Path, p: &Plan, changes: &[Applied], phase: &str) -> Result<()> {
    let mut file = File::create(dir.join("pending.json"))?;
    serde_json::to_writer_pretty(
        &mut file,
        &serde_json::json!({"phase":phase,"source":p.view.source,"target":p.view.target,"id":p.view.id,"mode":p.request.mode,"units":p.units.iter().map(|u|display(&u.relative)).collect::<Vec<_>>(),"changes":changes}),
    )?;
    file.sync_all()?;
    Ok(())
}
