#[cfg(feature = "transaction-test-hooks")]
pub use super::binary_files::BinaryFault;
pub use super::binary_files::{BinaryCheckpoint, BinaryOptions};
use super::{binary_files, instances::InstanceService};
use super::{
    game_activity::{self, ActivityStatus},
    mod_compatibility as compatibility,
};
use crate::{
    domain::*,
    storage::{GameDirectory, PortablePaths},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};

pub use crate::storage::file_errors::ModOperationError;
struct PreparedPlan {
    preview: ModOperationPreview,
    files: binary_files::BinaryPlan,
    instances: Vec<InstanceRecord>,
    inventory: Vec<(GameDirectory, String)>,
    created: Instant,
}

#[derive(Clone)]
pub struct ModOperationService {
    paths: PortablePaths,
    instances: InstanceService,
    plans: Arc<Mutex<HashMap<String, PreparedPlan>>>,
    active: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

impl ModOperationService {
    pub fn open(
        paths: PortablePaths,
        instances: InstanceService,
    ) -> Result<Self, ModOperationError> {
        crate::storage::initialize_database(&paths.database())?;
        Ok(Self {
            paths,
            instances,
            plans: Arc::new(Mutex::new(HashMap::new())),
            active: Arc::new(Mutex::new(HashMap::new())),
        })
    }
    fn game(&self, instance: &InstanceRecord) -> Result<GameDirectory, ModOperationError> {
        let game = GameDirectory::open(Path::new(&instance.game_directory))?;
        if game.identity != instance.physical_identity {
            return Err(ModOperationError::Rule("INSTANCE_ROOT_CHANGED"));
        }
        Ok(game)
    }

    pub fn preview(
        &self,
        request: ModOperationRequest,
    ) -> Result<ModOperationPreview, ModOperationError> {
        let instance = self.instances.get(&request.instance_id)?;
        let game = self.game(&instance)?;
        let mut instances = vec![instance.clone()];
        let mut incoming = None;
        let mut affected = Vec::new();
        let mut impacts = Vec::new();
        let mut files = if request.action == ModAction::Restore {
            binary_files::restore_plan(
                &self.paths,
                request
                    .restore_operation_id
                    .as_deref()
                    .ok_or(ModOperationError::Rule("INVALID_INPUT"))?,
            )?
        } else {
            let selected = if request.action != ModAction::Import {
                Some(
                    self.instances.mod_detail(
                        &instance.id,
                        request
                            .artifact_id
                            .as_deref()
                            .ok_or(ModOperationError::Rule("INVALID_INPUT"))?,
                    )?,
                )
            } else {
                None
            };
            if let Some(selected) = &selected {
                let path = game.resolve(Path::new(&selected.relative_path))?;
                let actual = binary_files::hash_file(&path.path)?;
                if selected.sha256.as_deref() != Some(&actual.0) {
                    return Err(ModOperationError::Rule("PLAN_SOURCE_CHANGED"));
                }
                affected.extend(selected.mods.iter().map(|m| m.id.clone()));
            }
            let mut steps = Vec::new();
            let mut payloads = Vec::new();
            match request.action {
                ModAction::Import | ModAction::Replace => {
                    let source = PathBuf::from(
                        request
                            .source_file
                            .as_deref()
                            .ok_or(ModOperationError::Rule("INVALID_INPUT"))?,
                    );
                    if !source.is_absolute()
                        || source.to_string_lossy().len() > 32768
                        || !source
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
                    {
                        return Err(ModOperationError::Rule("INVALID_JAR_SOURCE"));
                    }
                    let hash = binary_files::hash_file(&source)?;
                    let (mods, issues) = crate::adapters::mod_metadata::read(
                        super::scan::open_read(&source)?,
                        &hash.0,
                        &AtomicBool::new(false),
                    );
                    assess_incoming(&instance, &mods, &issues, &mut impacts);
                    affected.extend(mods.iter().flat_map(|m| {
                        std::iter::once(m.id.clone()).chain(m.provides.iter().cloned())
                    }));
                    let relative = if request.action == ModAction::Replace {
                        let selected = selected
                            .as_ref()
                            .ok_or(ModOperationError::Rule("INVALID_INPUT"))?;
                        let ids = |mods: &[ModDeclaration]| {
                            mods.iter()
                                .filter(|m| {
                                    m.nested_path.is_none()
                                        && (instance.environment.loader == LoaderKind::Unknown
                                            || m.loader == instance.environment.loader)
                                })
                                .map(|m| (format!("{:?}", m.loader), m.id.clone()))
                                .collect::<std::collections::BTreeSet<_>>()
                        };
                        if ids(&selected.mods) != ids(&mods) {
                            impacts.push(compatibility::impact(
                                "REPLACEMENT_ID_MISMATCH",
                                ImpactLevel::Block,
                                ui_text!("errors.topLevelModIdentitiesDiffer").into(),
                            ));
                        }
                        selected.relative_path.clone()
                    } else {
                        format!(
                            "mods/{}",
                            source
                                .file_name()
                                .and_then(|v| v.to_str())
                                .ok_or(ModOperationError::Rule("INVALID_JAR_SOURCE"))?
                        )
                    };
                    let step = binary_files::step(&instance, relative, Some(hash))?;
                    if request.action == ModAction::Import
                        && step.before_sha256.is_some()
                        && step.before_sha256 != step.after_sha256
                    {
                        impacts.push(compatibility::impact(
                            "TARGET_EXISTS",
                            ImpactLevel::Block,
                            ui_text!("errors.targetAlreadyExistsUseVersionReplacementTo").into(),
                        ));
                    }
                    steps.push(step);
                    payloads.push(Some(source));
                    incoming = Some(mods);
                }
                ModAction::Remove => {
                    let selected = selected
                        .as_ref()
                        .ok_or(ModOperationError::Rule("INVALID_INPUT"))?;
                    if !selected.issues.is_empty() {
                        impacts.push(compatibility::impact(
                            "REMOVAL_METADATA_UNKNOWN",
                            ImpactLevel::Unknown,
                            ui_text!("errors.reviewThisFileBeforeRemovalItsMod").into(),
                        ));
                    }
                    steps.push(binary_files::step(
                        &instance,
                        selected.relative_path.clone(),
                        None,
                    )?);
                    payloads.push(None);
                }
                ModAction::Copy | ModAction::Move | ModAction::Enable | ModAction::Disable => {
                    let selected = selected
                        .as_ref()
                        .ok_or(ModOperationError::Rule("INVALID_INPUT"))?;
                    let target = if matches!(request.action, ModAction::Copy | ModAction::Move) {
                        self.instances.get(
                            request
                                .target_instance_id
                                .as_deref()
                                .ok_or(ModOperationError::Rule("INVALID_INPUT"))?,
                        )?
                    } else {
                        instance.clone()
                    };
                    let target_game = self.game(&target)?;
                    if target.id != instance.id {
                        instances.push(target.clone());
                    }
                    let path = game.resolve(Path::new(&selected.relative_path))?;
                    let hash = binary_files::hash_file(&path.path)?;
                    let (mods, issues) = crate::adapters::mod_metadata::read(
                        super::scan::open_read(&path.path)?,
                        &hash.0,
                        &AtomicBool::new(false),
                    );
                    if request.action != ModAction::Disable {
                        assess_incoming(&target, &mods, &issues, &mut impacts);
                    }
                    incoming = Some(mods);
                    let directory = if request.action == ModAction::Disable {
                        ".mmcm-disabled"
                    } else {
                        "mods"
                    };
                    let name = Path::new(&selected.relative_path)
                        .file_name()
                        .and_then(|v| v.to_str())
                        .ok_or(ModOperationError::Rule("MOD_PATH_INVALID"))?;
                    let destination = format!("{directory}/{name}");
                    let step = binary_files::step(&target, destination.clone(), Some(hash))?;
                    if step.before_sha256.is_some() && step.before_sha256 != step.after_sha256 {
                        impacts.push(compatibility::impact(
                            "TARGET_EXISTS",
                            ImpactLevel::Block,
                            ui_text!("errors.differentFileWithSameNameMoveAnd").into(),
                        ));
                    }
                    let same = game.identity == target_game.identity
                        && destination.eq_ignore_ascii_case(&selected.relative_path);
                    steps.push(step);
                    payloads.push(Some(path.path));
                    if !same
                        && matches!(
                            request.action,
                            ModAction::Move | ModAction::Enable | ModAction::Disable
                        )
                    {
                        steps.push(binary_files::step(
                            &instance,
                            selected.relative_path.clone(),
                            None,
                        )?);
                        payloads.push(None);
                    }
                }
                ModAction::Restore => unreachable!(),
            }
            let no_change = steps.iter().all(|s| s.before_sha256 == s.after_sha256);
            binary_files::BinaryPlan {
                record: FileOperationRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    schema_version: 1,
                    action: request.action,
                    state: OperationState::Planned,
                    steps,
                    parent_operation_id: None,
                    restored_by: None,
                    error_code: None,
                    created_at_unix_ms: crate::storage::operation_log::now_ms()?.to_string(),
                    no_change,
                },
                payloads,
                authority: Vec::new(),
                inventory: Vec::new(),
            }
        };
        if request.action == ModAction::Restore {
            instances.clear();
            let registered = self.instances.list()?;
            for step in &mut files.record.steps {
                let current = registered
                    .iter()
                    .find(|i| i.id == step.instance_id)
                    .or_else(|| {
                        registered
                            .iter()
                            .find(|i| i.physical_identity == step.root_identity)
                    })
                    .ok_or(ModOperationError::Rule("INSTANCE_NOT_FOUND"))?
                    .clone();
                if current.physical_identity != step.root_identity {
                    return Err(ModOperationError::Rule("INSTANCE_ROOT_CHANGED"));
                }
                if !instances.iter().any(|v| v.id == current.id) {
                    instances.push(current.clone());
                }
                step.instance_id = current.id;
            }
        }
        let mut inventory = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for current in &instances {
            let root = self.game(current)?;
            if self.instances.scan_running(&root.identity) {
                return Err(ModOperationError::Rule("SCAN_BUSY"));
            }
            let writes = files
                .record
                .steps
                .iter()
                .any(|s| s.root_identity == root.identity && s.before_sha256 != s.after_sha256);
            if current.read_only && writes {
                impacts.push(compatibility::impact(
                    "INSTANCE_READ_ONLY",
                    ImpactLevel::Block,
                    format!(
                        ui_text!("errors.isReadOnlyAllowModChangesFirst"),
                        detail = current.name
                    ),
                ));
            }
            if request.action != ModAction::Restore
                && binary_files::pending_for_root(&self.paths.database(), &root.identity)?
            {
                impacts.push(compatibility::impact(
                    "INSTANCE_RECOVERY_PENDING",
                    ImpactLevel::Block,
                    format!(
                        ui_text!("errors.hasPendingOperationsRecoverOrConfirmCurrent"),
                        detail = current.name
                    ),
                ));
            }
            let activity = game_activity::inspect(&root);
            match activity {
                ActivityStatus::Running => impacts.push(compatibility::impact(
                    "GAME_RUNNING",
                    ImpactLevel::Block,
                    format!(
                        ui_text!("errors.hasAnActiveJavaGameProcessWait"),
                        detail = current.name
                    ),
                )),
                ActivityStatus::Unknown => impacts.push(compatibility::impact(
                    "GAME_ACTIVITY_UNKNOWN",
                    ImpactLevel::Unknown,
                    format!(
                        ui_text!("errors.cannotVerifyGameActivityForCloseThe"),
                        detail = current.name
                    ),
                )),
                ActivityStatus::Idle => (),
            }
            if seen.insert(root.identity.clone()) {
                let before = compatibility::catalog(&root)?;
                if current.environment.loader == LoaderKind::Fabric
                    && root
                        .path()
                        .join("config/fabric_loader_dependencies.json")
                        .try_exists()?
                {
                    impacts.push(compatibility::impact(
                        "DEPENDENCY_OVERRIDE_UNKNOWN",
                        ImpactLevel::Unknown,
                        format!(
                            ui_text!("errors.usesFabricDependencyOverridesReviewOverridesAgainst"),
                            detail = current.name
                        ),
                    ));
                }
                for (path, mods) in &before {
                    if files.record.steps.iter().any(|s| {
                        s.root_identity == root.identity
                            && s.relative_path == *path
                            && s.before_sha256 != s.after_sha256
                    }) {
                        affected.extend(mods.iter().flat_map(|m| {
                            std::iter::once(m.id.clone()).chain(m.provides.iter().cloned())
                        }));
                    }
                }
                let mut after = before.clone();
                for (index, step) in files
                    .record
                    .steps
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.root_identity == root.identity)
                {
                    if step.before_sha256 == step.after_sha256 {
                        continue;
                    }
                    after.retain(|(p, _)| p != &step.relative_path);
                    if step.after_sha256.is_some() {
                        let mods = if request.action == ModAction::Restore {
                            let path = files.payloads[index]
                                .as_ref()
                                .ok_or(ModOperationError::Rule("OPERATION_LOG_INVALID"))?;
                            crate::adapters::mod_metadata::read(
                                super::scan::open_read(path)?,
                                step.after_sha256.as_deref().unwrap_or(""),
                                &AtomicBool::new(false),
                            )
                            .0
                        } else {
                            incoming.clone().unwrap_or_default()
                        };
                        affected.extend(mods.iter().flat_map(|m| {
                            std::iter::once(m.id.clone()).chain(m.provides.iter().cloned())
                        }));
                        after.push((step.relative_path.clone(), mods));
                    }
                }
                impacts.extend(compatibility::check(current, &before, &after, &affected));
                inventory.push((root, compatibility::inventory(&self.game(current)?)?));
            }
            files.authority.push((
                current.id.clone(),
                serde_json::to_string(&current.environment)?,
            ));
        }
        affected.sort();
        affected.dedup();
        files.inventory = inventory
            .iter()
            .map(|(root, signature)| (root.clone(), signature.clone()))
            .collect();
        let preview = ModOperationPreview {
            id: files.record.id.clone(),
            action: request.action,
            steps: files.record.steps.clone(),
            affected_mod_ids: affected,
            impacts,
            snapshot_bytes: files
                .record
                .steps
                .iter()
                .filter(|s| s.before_sha256 != s.after_sha256)
                .map(|s| s.before_size.parse::<u64>().unwrap_or(0))
                .sum::<u64>()
                .to_string(),
            no_change: files.record.no_change,
        };
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        plans.retain(|_, p| p.created.elapsed().as_secs() < 300);
        if plans.len() >= 16 {
            return Err(ModOperationError::Rule("PLAN_QUEUE_FULL"));
        }
        plans.insert(
            preview.id.clone(),
            PreparedPlan {
                preview: preview.clone(),
                files,
                instances,
                inventory,
                created: Instant::now(),
            },
        );
        Ok(preview)
    }

    pub fn execute(
        &self,
        id: &str,
        acknowledged: &[String],
        confirmed_stopped: bool,
    ) -> Result<FileOperationRecord, ModOperationError> {
        self.execute_with_options(
            id,
            acknowledged,
            &mut BinaryOptions {
                confirmed_stopped,
                ..Default::default()
            },
        )
    }
    pub fn execute_with_options(
        &self,
        id: &str,
        acknowledged: &[String],
        options: &mut BinaryOptions<'_>,
    ) -> Result<FileOperationRecord, ModOperationError> {
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        let plan = plans
            .get(id)
            .ok_or(ModOperationError::Rule("PLAN_EXPIRED"))?;
        if plan.created.elapsed().as_secs() >= 300 {
            return Err(ModOperationError::Rule("PLAN_EXPIRED"));
        }
        if plan
            .preview
            .impacts
            .iter()
            .any(|i| i.level == ImpactLevel::Block)
        {
            return Err(ModOperationError::Rule("PLAN_BLOCKED"));
        }
        if plan
            .preview
            .impacts
            .iter()
            .any(|i| i.level == ImpactLevel::Unknown && !acknowledged.contains(&i.code))
        {
            return Err(ModOperationError::Rule("UNKNOWN_IMPACT_NOT_ACKNOWLEDGED"));
        }
        let plan = plans
            .remove(id)
            .ok_or(ModOperationError::Rule("PLAN_EXPIRED"))?;
        drop(plans);
        let cancellation = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if active.len() >= 2 {
                return Err(ModOperationError::Rule("INSTANCE_BUSY"));
            }
            active.insert(id.into(), cancellation.clone());
        }
        let result = (|| {
            for old in &plan.instances {
                if cancellation.load(std::sync::atomic::Ordering::Acquire) || options.cancelled() {
                    return Err(ModOperationError::Rule("OPERATION_CANCELLED"));
                }
                let current = self.instances.get(&old.id)?;
                if current.physical_identity != old.physical_identity
                    || serde_json::to_string(&current.environment)?
                        != serde_json::to_string(&old.environment)?
                {
                    return Err(ModOperationError::Rule("PLAN_ENVIRONMENT_CHANGED"));
                }
                if self.instances.scan_running(&current.physical_identity) {
                    return Err(ModOperationError::Rule("SCAN_BUSY"));
                }
                match options.activity(&self.game(&current)?) {
                    ActivityStatus::Running => return Err(ModOperationError::Rule("GAME_RUNNING")),
                    ActivityStatus::Unknown if !options.confirmed_stopped => {
                        return Err(ModOperationError::Rule("GAME_ACTIVITY_UNKNOWN"));
                    }
                    _ => (),
                }
            }
            for (root, signature) in &plan.inventory {
                if compatibility::inventory(root)? != *signature {
                    return Err(ModOperationError::Rule("PLAN_INVENTORY_CHANGED"));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            for (root, signature) in &plan.inventory {
                if compatibility::inventory(root)? != *signature {
                    return Err(ModOperationError::Rule("GAME_FILES_UNSTABLE"));
                }
            }
            let previous = options.cancellation.clone();
            if previous.is_none() {
                options.cancellation = Some(cancellation.clone());
            }
            let result = binary_files::apply(&self.paths, &plan.files, options);
            options.cancellation = previous;
            result
        })();
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        if let Ok(record) = &result {
            for current in &plan.instances {
                if record
                    .steps
                    .iter()
                    .any(|s| s.instance_id == current.id && s.applied)
                {
                    let _ = self.instances.start_scan(&current.id, |_| {});
                }
            }
        }
        result
    }
    pub fn cancel(&self, id: &str) -> bool {
        if let Some(flag) = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
        {
            flag.store(true, std::sync::atomic::Ordering::Release);
            true
        } else {
            false
        }
    }
    pub fn history(&self) -> Result<Vec<FileOperationRecord>, ModOperationError> {
        binary_files::history(&self.paths)
    }
    pub fn abandon_recovery(&self, id: &str) -> Result<(), ModOperationError> {
        if self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(id)
        {
            return Err(ModOperationError::Rule("INSTANCE_BUSY"));
        }
        binary_files::abandon(&self.paths, id)
    }
}

fn assess_incoming(
    instance: &InstanceRecord,
    mods: &[ModDeclaration],
    issues: &[String],
    impacts: &mut Vec<ModImpact>,
) {
    if mods.is_empty()
        || issues.iter().any(|v| {
            matches!(
                v.as_str(),
                "JAR_INVALID"
                    | "METADATA_INVALID"
                    | "JAR_RESOURCE_LIMIT"
                    | "NESTED_PATH_INVALID"
                    | "NESTED_JAR_MISSING"
            )
        })
    {
        impacts.push(compatibility::impact(
            "JAR_NOT_INSTALLABLE",
            ImpactLevel::Block,
            ui_text!("errors.corruptInvalidOrOversizedJARInstallationRefused").into(),
        ));
    }
    let top = mods
        .iter()
        .filter(|m| m.nested_path.is_none())
        .collect::<Vec<_>>();
    if instance.environment.loader != LoaderKind::Unknown
        && !top.iter().any(|m| m.loader == instance.environment.loader)
    {
        impacts.push(compatibility::impact(
            "LOADER_MISMATCH",
            ImpactLevel::Block,
            format!(
                ui_text!("errors.jarDoesNotDeclareLoader"),
                loader = format!("{:?}", instance.environment.loader)
            ),
        ));
    }
    if matches!(instance.environment.loader, LoaderKind::Forge) {
        impacts.push(compatibility::impact(
            "LOADER_WRITE_UNSUPPORTED",
            ImpactLevel::Block,
            ui_text!("errors.onlyNeoForgeAndFabricWritesSupported").into(),
        ));
    }
    if !issues.is_empty() {
        impacts.push(compatibility::impact(
            "JAR_METADATA_UNKNOWN",
            ImpactLevel::Unknown,
            format!(
                ui_text!("errors.unconfirmedNestedMetadata"),
                detail = issues.join("、")
            ),
        ));
    }
}
