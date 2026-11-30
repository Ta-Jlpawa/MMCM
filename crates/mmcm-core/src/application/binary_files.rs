use super::{
    game_activity::{self, ActivityStatus},
    scan::open_read,
};
use crate::storage::file_errors::ModOperationError as Error;
use crate::{
    domain::*,
    storage::{GameDirectory, PortablePaths, game_paths::validate_relative, platform},
};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub const MAX_JAR_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) struct BinaryPlan {
    pub record: FileOperationRecord,
    pub payloads: Vec<Option<PathBuf>>,
    pub authority: Vec<(String, String)>,
    pub inventory: Vec<(GameDirectory, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryCheckpoint {
    Planned,
    Prepared,
    BeforeStep(usize),
    Mutated(usize),
    StepApplied(usize),
    Completed,
}
#[cfg(feature = "transaction-test-hooks")]
#[derive(Debug, Clone, Copy)]
pub enum BinaryFault {
    Space,
    Snapshot,
    BeforeStep(usize),
}
#[derive(Default)]
pub struct BinaryOptions<'a> {
    pub cancellation: Option<std::sync::Arc<AtomicBool>>,
    pub observer: Option<&'a mut dyn FnMut(BinaryCheckpoint)>,
    pub confirmed_stopped: bool,
    #[cfg(feature = "transaction-test-hooks")]
    pub activity_override: Option<ActivityStatus>,
    #[cfg(feature = "transaction-test-hooks")]
    pub fault: Option<BinaryFault>,
}
impl BinaryOptions<'_> {
    fn notify(&mut self, checkpoint: BinaryCheckpoint) {
        if let Some(observer) = self.observer.as_mut() {
            observer(checkpoint);
        }
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }
    pub(crate) fn activity(&self, root: &GameDirectory) -> ActivityStatus {
        #[cfg(feature = "transaction-test-hooks")]
        if let Some(status) = self.activity_override {
            return status;
        }
        game_activity::inspect(root)
    }
    fn check_activity(&self, root: &GameDirectory) -> Result<(), Error> {
        match self.activity(root) {
            ActivityStatus::Running => Err(Error::Rule("GAME_RUNNING")),
            ActivityStatus::Unknown if !self.confirmed_stopped => {
                Err(Error::Rule("GAME_ACTIVITY_UNKNOWN"))
            }
            _ => Ok(()),
        }
    }
}

pub(crate) fn hash_file(path: &Path) -> Result<(String, u64), Error> {
    let mut file = open_read(path)?;
    hash_reader(&mut file)
}
fn hash_reader(reader: &mut impl Read) -> Result<(String, u64), Error> {
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    let mut size = 0;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        crate::storage::diagnostics::count(&crate::storage::diagnostics::HASH_BYTES, count as u64);
        if size > MAX_JAR_BYTES {
            return Err(Error::Rule("JAR_RESOURCE_LIMIT"));
        }
        digest.update(&buffer[..count]);
    }
    Ok((format!("{:x}", digest.finalize()), size))
}
pub(crate) fn jar_relative(relative: &str) -> Result<(), Error> {
    validate_relative(Path::new(relative))?;
    let normalized = relative.replace('\\', "/");
    let parts = normalized.split('/').collect::<Vec<_>>();
    if parts.len() != 2
        || !matches!(parts[0], "mods" | ".mmcm-disabled")
        || !parts[1].to_ascii_lowercase().ends_with(".jar")
    {
        return Err(Error::Rule("MOD_PATH_INVALID"));
    }
    Ok(())
}
fn root(step: &FileStep) -> Result<GameDirectory, Error> {
    jar_relative(&step.relative_path)?;
    let root = GameDirectory::open(Path::new(&step.instance_root))?;
    if root.identity != step.root_identity {
        return Err(Error::Rule("INSTANCE_ROOT_CHANGED"));
    }
    Ok(root)
}
struct GuardedPath {
    path: PathBuf,
    _guards: Vec<File>,
}
fn resolve(step: &FileStep, create: bool) -> Result<GuardedPath, Error> {
    let root = root(step)?;
    let guard = platform::directory_guard(root.path())?;
    let relative = Path::new(&step.relative_path);
    let parent = root
        .path()
        .join(relative.parent().ok_or(Error::Rule("MOD_PATH_INVALID"))?);
    let mut guards = vec![guard];
    if !parent.exists() && create {
        fs::create_dir(&parent)?;
    }
    match platform::directory_guard(&parent) {
        Ok(guard) => guards.push(guard),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => (),
        Err(error) => return Err(error.into()),
    }
    let path = root.path().join(relative);
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let _resolved = root.resolve(relative)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    Ok(GuardedPath {
        path,
        _guards: guards,
    })
}
pub(crate) fn current_hash(step: &FileStep) -> Result<Option<String>, Error> {
    let resolved = resolve(step, false)?;
    match hash_file(&resolved.path) {
        Ok((hash, _)) => Ok(Some(hash)),
        Err(Error::Instance(super::instances::InstanceError::Io(error)))
            if error.kind() == std::io::ErrorKind::NotFound =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
pub(crate) fn step(
    instance: &InstanceRecord,
    relative: String,
    after: Option<(String, u64)>,
) -> Result<FileStep, Error> {
    jar_relative(&relative)?;
    let mut step = FileStep {
        instance_id: instance.id.clone(),
        instance_root: instance.game_directory.clone(),
        root_identity: instance.physical_identity.clone(),
        relative_path: relative,
        before_sha256: None,
        after_sha256: after.as_ref().map(|v| v.0.clone()),
        before_size: "0".into(),
        after_size: after.map_or("0".into(), |v| v.1.to_string()),
        snapshot: None,
        applied: false,
    };
    let path = resolve(&step, false)?;
    match hash_file(&path.path) {
        Ok((hash, size)) => {
            step.before_sha256 = Some(hash);
            step.before_size = size.to_string();
        }
        Err(Error::Instance(super::instances::InstanceError::Io(error)))
            if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(step)
}

fn connection(paths: &PortablePaths) -> Result<Connection, Error> {
    let c = Connection::open(paths.database())?;
    c.busy_timeout(Duration::from_secs(3))?;
    c.pragma_update(None, "synchronous", "FULL")?;
    c.pragma_update(None, "foreign_keys", true)?;
    Ok(c)
}
fn tag(state: OperationState) -> Result<String, Error> {
    Ok(serde_json::to_value(state)?
        .as_str()
        .ok_or(Error::Rule("OPERATION_LOG_INVALID"))?
        .into())
}
fn save(paths: &PortablePaths, record: &FileOperationRecord, insert: bool) -> Result<(), Error> {
    let mut c = connection(paths)?;
    let tx = c.transaction()?;
    let text = serde_json::to_string(record)?;
    if insert {
        tx.execute(
            "INSERT INTO file_operations VALUES(?1,?2,?3,?4)",
            params![
                record.id,
                tag(record.state)?,
                text,
                record
                    .created_at_unix_ms
                    .parse::<i64>()
                    .map_err(|_| Error::Rule("OPERATION_LOG_INVALID"))?
            ],
        )?;
        let roots = record
            .steps
            .iter()
            .map(|s| s.root_identity.as_str())
            .collect::<HashSet<_>>();
        for identity in roots {
            tx.execute(
                "INSERT INTO file_operation_roots VALUES(?1,?2)",
                params![record.id, identity],
            )?;
        }
    } else {
        tx.execute(
            "UPDATE file_operations SET state=?2,record=?3 WHERE id=?1",
            params![record.id, tag(record.state)?, text],
        )?;
    }
    if record.state == OperationState::Completed
        && let Some(parent_id) = &record.parent_operation_id
    {
        let text: String = tx.query_row(
            "SELECT record FROM file_operations WHERE id=?1",
            [parent_id],
            |row| row.get(0),
        )?;
        let mut parent: FileOperationRecord = serde_json::from_str(&text)?;
        parent.restored_by = Some(record.id.clone());
        if parent.state.is_pending() {
            parent.state = OperationState::Cancelled;
        }
        tx.execute(
            "UPDATE file_operations SET state=?2,record=?3 WHERE id=?1",
            params![
                parent.id,
                tag(parent.state)?,
                serde_json::to_string(&parent)?
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}
pub(crate) fn history(paths: &PortablePaths) -> Result<Vec<FileOperationRecord>, Error> {
    let c = connection(paths)?;
    let mut q = c.prepare("SELECT record FROM file_operations WHERE state IN ('planned','prepared','applying','recoveryRequired') OR id IN (SELECT id FROM file_operations ORDER BY created_at DESC LIMIT 100) ORDER BY created_at DESC")?;
    q.query_map([], |r| r.get::<_, String>(0))?
        .map(|r| Ok(serde_json::from_str(&r?)?))
        .collect()
}
pub(crate) fn get(paths: &PortablePaths, id: &str) -> Result<FileOperationRecord, Error> {
    if uuid::Uuid::parse_str(id).is_err() {
        return Err(Error::Rule("OPERATION_LOG_INVALID"));
    }
    let text: String = connection(paths)?.query_row(
        "SELECT record FROM file_operations WHERE id=?1",
        [id],
        |r| r.get(0),
    )?;
    let record: FileOperationRecord = serde_json::from_str(&text)?;
    if record.id != id || record.schema_version != 1 || record.steps.len() > 4 {
        return Err(Error::Rule("OPERATION_LOG_INVALID"));
    }
    for (index, step) in record.steps.iter().enumerate() {
        jar_relative(&step.relative_path)?;
        if step
            .snapshot
            .as_ref()
            .is_some_and(|s| s != &snapshot_name(id, index))
        {
            return Err(Error::Rule("SNAPSHOT_INVALID"));
        }
    }
    Ok(record)
}
pub(crate) fn pending_for_root(database: &Path, identity: &str) -> Result<bool, rusqlite::Error> {
    Connection::open(database)?.query_row("SELECT EXISTS(SELECT 1 FROM file_operation_roots r JOIN file_operations o ON o.id=r.operation_id WHERE r.root_identity=?1 AND o.state IN ('planned','prepared','applying','recoveryRequired'))",[identity],|r|r.get(0))
}
fn snapshot_name(id: &str, index: usize) -> String {
    format!("snapshots/binary-{id}-{index}.bin")
}
fn stage_name(id: &str, index: usize) -> String {
    format!(".mmcm-{id}-{index}.tmp")
}
fn copy_verified(
    source: &Path,
    destination: &Path,
    expected: &str,
    options: &BinaryOptions<'_>,
) -> Result<(), Error> {
    let mut input = open_read(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    let mut total = 0;
    loop {
        if options.cancelled() {
            return Err(Error::Rule("OPERATION_CANCELLED"));
        }
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > MAX_JAR_BYTES {
            return Err(Error::Rule("JAR_RESOURCE_LIMIT"));
        }
        output.write_all(&buffer[..count])?;
        digest.update(&buffer[..count]);
    }
    output.sync_all()?;
    drop(output);
    if format!("{:x}", digest.finalize()) != expected || hash_file(destination)?.0 != expected {
        return Err(Error::Rule("PLAN_SOURCE_CHANGED"));
    }
    Ok(())
}
fn delete_verified(path: &Path, expected: &str) -> Result<(), Error> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .access_mode(0x80000000 | 0x10000)
            .share_mode(1)
            .custom_flags(0x00200000);
    }
    let mut file = options.open(path)?;
    if !platform::regular_file(&file)? || file.metadata()?.permissions().readonly() {
        return Err(Error::Rule("FILE_READ_ONLY"));
    }
    if hash_reader(&mut file)?.0 != expected {
        return Err(Error::Rule("PLAN_SOURCE_CHANGED"));
    }
    platform::delete_open(&file)?;
    drop(file);
    Ok(())
}

pub(crate) fn apply(
    paths: &PortablePaths,
    plan: &BinaryPlan,
    options: &mut BinaryOptions<'_>,
) -> Result<FileOperationRecord, Error> {
    let mut record = plan.record.clone();
    let mut roots = BTreeMap::new();
    for step in &record.steps {
        roots.insert(step.root_identity.clone(), root(step)?);
    }
    for (game, _) in &plan.inventory {
        roots.insert(game.identity.clone(), game.clone());
    }
    let mut locks = Vec::new();
    let mut guards = Vec::new();
    for (identity, root) in &roots {
        guards.push(platform::directory_guard(root.path())?);
        locks.push(platform::DirectoryMutex::acquire("Instance", identity)?);
        options.check_activity(root)?;
    }
    let _data = platform::data_mutex(paths.data_root())?;
    let _snapshots = platform::directory_guard(&paths.data_root().join("snapshots"))?;
    let check_inventory = || -> Result<(), Error> {
        for (game, signature) in &plan.inventory {
            if super::mod_compatibility::inventory(game)? != *signature {
                return Err(Error::Rule("PLAN_INVENTORY_CHANGED"));
            }
        }
        Ok(())
    };
    check_inventory()?;
    for (id, environment) in &plan.authority {
        let (read_only, current, identity): (bool, String, String) = connection(paths)?.query_row(
            "SELECT read_only,environment,physical_identity FROM instances WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if current != *environment {
            return Err(Error::Rule("PLAN_ENVIRONMENT_CHANGED"));
        }
        if read_only
            && record
                .steps
                .iter()
                .any(|s| s.root_identity == identity && s.before_sha256 != s.after_sha256)
        {
            return Err(Error::Rule("INSTANCE_READ_ONLY"));
        }
    }
    let mut ancestors = HashSet::new();
    let mut parent = record.parent_operation_id.clone();
    while let Some(id) = parent {
        if !ancestors.insert(id.clone()) || ancestors.len() > 64 {
            return Err(Error::Rule("OPERATION_LOG_INVALID"));
        }
        parent = get(paths, &id)?.parent_operation_id;
    }
    let c = connection(paths)?;
    for identity in roots.keys() {
        let old_pending:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM operation_files f JOIN operations o ON o.id=f.operation_id WHERE f.root_identity=?1 AND o.state IN ('planned','prepared','applying','recoveryRequired'))",[identity],|r|r.get(0))?;
        if old_pending {
            return Err(Error::Rule("INSTANCE_RECOVERY_PENDING"));
        }
        let mut q=c.prepare("SELECT o.id FROM file_operations o JOIN file_operation_roots r ON o.id=r.operation_id WHERE r.root_identity=?1 AND o.state IN ('planned','prepared','applying','recoveryRequired')")?;
        for id in q.query_map([identity], |r| r.get::<_, String>(0))? {
            if !ancestors.contains(&id?) {
                return Err(Error::Rule("INSTANCE_RECOVERY_PENDING"));
            }
        }
    }
    for step in &record.steps {
        if current_hash(step)? != step.before_sha256 {
            return Err(Error::Rule("PLAN_SOURCE_CHANGED"));
        }
    }
    if record.no_change {
        record.state = OperationState::Completed;
        if record.parent_operation_id.is_some() {
            save(paths, &record, true)?;
        }
        return Ok(record);
    }
    if options.cancelled() {
        return Err(Error::Rule("OPERATION_CANCELLED"));
    }
    let snapshot_bytes = record
        .steps
        .iter()
        .map(|s| s.before_size.parse::<u64>().unwrap_or(MAX_JAR_BYTES))
        .sum::<u64>();
    if platform::available_space(paths.data_root())? < snapshot_bytes + 1024 * 1024 {
        return Err(Error::Rule("DISK_SPACE_INSUFFICIENT"));
    }
    #[cfg(feature = "transaction-test-hooks")]
    if matches!(options.fault, Some(BinaryFault::Space)) {
        return Err(Error::Rule("DISK_SPACE_INSUFFICIENT"));
    }
    for (identity, root) in &roots {
        let bytes = record
            .steps
            .iter()
            .filter(|s| &s.root_identity == identity)
            .map(|s| s.after_size.parse::<u64>().unwrap_or(MAX_JAR_BYTES))
            .sum::<u64>();
        if platform::available_space(root.path())? < bytes + 1024 * 1024 {
            return Err(Error::Rule("DISK_SPACE_INSUFFICIENT"));
        }
    }
    save(paths, &record, true)?;
    options.notify(BinaryCheckpoint::Planned);
    let mut staged = Vec::new();
    let result = (|| -> Result<(), Error> {
        for (index, step) in record.steps.iter_mut().enumerate() {
            if step.before_sha256 == step.after_sha256 {
                staged.push(PathBuf::new());
                continue;
            }
            let resolved = resolve(step, true)?;
            if step.before_sha256.is_some()
                && fs::metadata(&resolved.path)?.permissions().readonly()
            {
                return Err(Error::Rule("FILE_READ_ONLY"));
            }
            if let Some(before) = &step.before_sha256 {
                #[cfg(feature = "transaction-test-hooks")]
                if matches!(options.fault, Some(BinaryFault::Snapshot)) {
                    return Err(Error::Rule("SNAPSHOT_WRITE_FAILED"));
                }
                let name = snapshot_name(&record.id, index);
                copy_verified(
                    &resolved.path,
                    &paths.data_root().join(&name),
                    before,
                    options,
                )?;
                step.snapshot = Some(name);
            }
            if let Some(after) = &step.after_sha256 {
                let stage = resolved
                    .path
                    .parent()
                    .ok_or(Error::Rule("MOD_PATH_INVALID"))?
                    .join(stage_name(&record.id, index));
                let payload = plan
                    .payloads
                    .get(index)
                    .and_then(Option::as_ref)
                    .ok_or(Error::Rule("OPERATION_LOG_INVALID"))?;
                staged.push(stage.clone());
                copy_verified(payload, &stage, after, options)?;
            } else {
                staged.push(PathBuf::new());
            }
        }
        record.state = OperationState::Prepared;
        save(paths, &record, false)?;
        options.notify(BinaryCheckpoint::Prepared);
        if options.cancelled() {
            return Err(Error::Rule("OPERATION_CANCELLED"));
        }
        check_inventory()?;
        record.state = OperationState::Applying;
        save(paths, &record, false)?;
        for (index, staged_path) in staged.iter().enumerate().take(record.steps.len()) {
            if options.cancelled() {
                return Err(Error::Rule("OPERATION_CANCELLED"));
            }
            options.check_activity(
                roots
                    .get(&record.steps[index].root_identity)
                    .ok_or(Error::Rule("OPERATION_LOG_INVALID"))?,
            )?;
            options.notify(BinaryCheckpoint::BeforeStep(index));
            #[cfg(feature = "transaction-test-hooks")]
            if matches!(options.fault,Some(BinaryFault::BeforeStep(i)) if i==index) {
                return Err(Error::Rule("FILE_IN_USE"));
            }
            let step = &record.steps[index];
            if current_hash(step)? != step.before_sha256 {
                return Err(Error::Rule("PLAN_SOURCE_CHANGED"));
            }
            if step.before_sha256 == step.after_sha256 {
                record.steps[index].applied = true;
                continue;
            }
            let resolved = resolve(step, true)?;
            match (&step.before_sha256, &step.after_sha256) {
                (Some(_), Some(_)) => platform::replace(&resolved.path, staged_path)?,
                (None, Some(_)) => platform::install_new(&resolved.path, staged_path)?,
                (Some(before), None) => delete_verified(&resolved.path, before)?,
                (None, None) => (),
            }
            options.notify(BinaryCheckpoint::Mutated(index));
            if current_hash(step)? != step.after_sha256 {
                return Err(Error::Rule("FILE_VERIFICATION_FAILED"));
            }
            record.steps[index].applied = true;
            save(paths, &record, false)?;
            options.notify(BinaryCheckpoint::StepApplied(index));
        }
        record.state = OperationState::Completed;
        save(paths, &record, false)?;
        options.notify(BinaryCheckpoint::Completed);
        Ok(())
    })();
    if let Err(error) = result {
        let original = record
            .steps
            .iter()
            .all(|s| current_hash(s).ok() == Some(s.before_sha256.clone()));
        record.state = if original {
            if error.code() == "OPERATION_CANCELLED" {
                OperationState::Cancelled
            } else {
                OperationState::Failed
            }
        } else {
            OperationState::RecoveryRequired
        };
        record.error_code = Some(error.code().into());
        save(paths, &record, false)?;
    }
    for path in staged.into_iter().filter(|p| !p.as_os_str().is_empty()) {
        if path.exists() && open_read(&path).is_ok() {
            let _ = fs::remove_file(path);
        }
    }
    Ok(record)
}

pub(crate) fn restore_plan(paths: &PortablePaths, id: &str) -> Result<BinaryPlan, Error> {
    let original = get(paths, id)?;
    let _guard = platform::directory_guard(&paths.data_root().join("snapshots"))?;
    if original.restored_by.is_some() {
        return Err(Error::Rule("OPERATION_ALREADY_RESTORED"));
    }
    let mut steps = Vec::new();
    let mut payloads = Vec::new();
    for (index, step) in original.steps.iter().enumerate().rev() {
        let current = current_hash(step)?;
        let unchanged = current == step.before_sha256;
        if !unchanged && current != step.after_sha256 {
            return Err(Error::Rule("RECOVERY_CONFLICT"));
        }
        let payload = if unchanged {
            None
        } else if let Some(hash) = &step.before_sha256 {
            let name = snapshot_name(id, index);
            if step.snapshot.as_deref() != Some(&name) {
                return Err(Error::Rule("SNAPSHOT_INVALID"));
            }
            let path = paths.data_root().join(name);
            if hash_file(&path)
                .map_err(|_| Error::Rule("SNAPSHOT_INVALID"))?
                .0
                != *hash
            {
                return Err(Error::Rule("SNAPSHOT_INVALID"));
            }
            Some(path)
        } else {
            None
        };
        steps.push(FileStep {
            before_sha256: current,
            after_sha256: step.before_sha256.clone(),
            before_size: if unchanged {
                step.before_size.clone()
            } else {
                step.after_size.clone()
            },
            after_size: step.before_size.clone(),
            snapshot: None,
            applied: false,
            ..step.clone()
        });
        payloads.push(payload);
    }
    let now = super::super::storage::operation_log::now_ms()?;
    let no_change = steps.iter().all(|s| s.before_sha256 == s.after_sha256);
    Ok(BinaryPlan {
        record: FileOperationRecord {
            id: uuid::Uuid::new_v4().to_string(),
            schema_version: 1,
            action: ModAction::Restore,
            state: OperationState::Planned,
            no_change,
            steps,
            parent_operation_id: Some(id.into()),
            restored_by: None,
            error_code: None,
            created_at_unix_ms: now.to_string(),
        },
        payloads,
        authority: Vec::new(),
        inventory: Vec::new(),
    })
}

pub(crate) fn abandon(paths: &PortablePaths, id: &str) -> Result<(), Error> {
    let _data = platform::data_mutex(paths.data_root())?;
    let mut record = get(paths, id)?;
    if !record.state.is_pending() {
        return Err(Error::Rule("OPERATION_NOT_PENDING"));
    }
    record.state = OperationState::Cancelled;
    record.error_code = Some("RECOVERY_ABANDONED".into());
    save(paths, &record, false)
}
