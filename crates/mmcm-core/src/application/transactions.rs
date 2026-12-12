use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    adapters::config::{self, fingerprint},
    domain::{
        CommitDisposition, CommitOutcome, ConfigEdit, ConfigFormat, ConfigPatchPreview,
        OperationKind, OperationRecord, OperationState, RecoveryInspection, RecoveryStatus,
    },
    storage::{
        GameDirectory, PortablePaths,
        game_paths::read_config,
        initialize_database,
        operation_log::{OperationLog, StoredOperation},
        platform,
    },
};

pub use crate::storage::file_errors::TransactionError;
// 计划不反序列化，候选内容只能由配置适配器或经过哈希校验的原始快照产生。
pub struct FileChangePlan {
    source_identity: Option<String>,
    pub(crate) root: GameDirectory,
    pub(crate) relative_path: PathBuf,
    pub(crate) format: ConfigFormat,
    pub(crate) source: Vec<u8>,
    pub(crate) preview: ConfigPatchPreview,
    pub(crate) kind: OperationKind,
    pub(crate) parent_operation_id: Option<String>,
}

impl FileChangePlan {
    pub fn preview(&self) -> &ConfigPatchPreview {
        &self.preview
    }
    pub fn relative_path(&self) -> &Path {
        &self.relative_path
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionCheckpoint {
    Planned,
    Prepared,
    Applying,
    Replaced,
    Completed,
}

#[cfg(feature = "transaction-test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionTestFault {
    InsufficientSpace,
    SnapshotWrite,
    BeforeReplace,
}

#[derive(Default)]
pub struct TransactionOptions<'a> {
    pub cancellation: Option<&'a AtomicBool>,
    pub on_checkpoint: Option<&'a mut dyn FnMut(TransactionCheckpoint)>,
    #[cfg(feature = "transaction-test-hooks")]
    pub test_fault: Option<TransactionTestFault>,
}

impl TransactionOptions<'_> {
    fn notify(&mut self, checkpoint: TransactionCheckpoint) {
        if let Some(observer) = self.on_checkpoint.as_mut() {
            observer(checkpoint);
        }
    }
    fn cancelled(&self) -> bool {
        self.cancellation
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }
}

#[derive(Debug, Clone)]
pub struct TransactionService {
    paths: PortablePaths,
}

impl TransactionService {
    pub fn open(paths: PortablePaths) -> Result<Self, TransactionError> {
        initialize_database(&paths.database())?;
        Ok(Self { paths })
    }

    pub fn prepare_patch(
        &self,
        root: &GameDirectory,
        relative_path: &Path,
        edits: &[ConfigEdit],
    ) -> Result<FileChangePlan, TransactionError> {
        let resolved = root.resolve(relative_path)?;
        let source = read_config(&resolved.path)?;
        let format = config::format_for_path(relative_path);
        let preview = config::preview_patch(format, &source, edits)?;
        Ok(FileChangePlan {
            source_identity: None,
            root: root.clone(),
            relative_path: relative_path.to_owned(),
            format,
            source,
            preview,
            kind: OperationKind::Apply,
            parent_operation_id: None,
        })
    }

    pub(crate) fn prepare_document(
        &self,
        root: &GameDirectory,
        relative: &Path,
        identity: &str,
        expected: &str,
        candidate: String,
    ) -> Result<FileChangePlan, TransactionError> {
        let resolved = root.resolve(relative)?;
        let source = read_config(&resolved.path)?;
        if fingerprint(&source) != expected
            || platform::identity(&fs::File::open(&resolved.path)?)? != identity
        {
            return Err(TransactionError::FileChanged);
        }
        Ok(FileChangePlan {
            root: root.clone(),
            relative_path: relative.to_owned(),
            format: config::format_for_path(relative),
            source,
            source_identity: Some(identity.to_owned()),
            kind: OperationKind::Apply,
            parent_operation_id: None,
            preview: ConfigPatchPreview {
                source_sha256: expected.to_owned(),
                candidate_sha256: fingerprint(candidate.as_bytes()),
                candidate_text: candidate,
                changes: vec![],
            },
        })
    }

    pub fn prepare_restore(&self, operation_id: &str) -> Result<FileChangePlan, TransactionError> {
        let log = OperationLog::open(&self.paths.database())?;
        let operation = log.get(operation_id)?;
        let root = self.root_for(&operation)?;
        let relative_path = PathBuf::from(&operation.record.relative_path);
        let resolved = root.resolve(&relative_path)?;
        let source = read_config(&resolved.path)?;
        let current = fingerprint(&source);
        if current != operation.record.candidate_sha256 && current != operation.record.source_sha256
        {
            return Err(TransactionError::RecoveryConflict);
        }
        let snapshot = self.snapshot(&operation)?;
        let candidate_sha256 = fingerprint(&snapshot);
        let candidate_text =
            String::from_utf8(snapshot).map_err(|_| TransactionError::SnapshotInvalid)?;
        Ok(FileChangePlan {
            source_identity: None,
            root,
            relative_path,
            format: operation.format,
            preview: ConfigPatchPreview {
                source_sha256: current,
                candidate_sha256,
                candidate_text,
                changes: Vec::new(),
            },
            source,
            kind: OperationKind::Restore,
            parent_operation_id: Some(operation_id.to_owned()),
        })
    }

    pub fn restore(
        &self,
        operation_id: &str,
        options: &mut TransactionOptions<'_>,
    ) -> Result<CommitOutcome, TransactionError> {
        let plan = self.prepare_restore(operation_id)?;
        self.commit(&plan, options)
    }

    pub fn commit(
        &self,
        plan: &FileChangePlan,
        options: &mut TransactionOptions<'_>,
    ) -> Result<CommitOutcome, TransactionError> {
        let resolved = plan.root.resolve(&plan.relative_path)?;
        let _instance_mutex = platform::DirectoryMutex::acquire("Instance", &plan.root.identity)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::WouldBlock {
                    TransactionError::InstanceBusy
                } else {
                    error.into()
                }
            })?;
        let _data_mutex = platform::data_mutex(self.paths.data_root()).map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                TransactionError::DataBusy
            } else {
                error.into()
            }
        })?;
        let mut log = OperationLog::open(&self.paths.database())?;
        self.check_pending(&log, plan)?;
        if super::binary_files::pending_for_root(&self.paths.database(), &plan.root.identity)? {
            return Err(TransactionError::PendingRecovery);
        }
        self.check_source(plan, &resolved.path)?;
        if plan.preview.source_sha256 == plan.preview.candidate_sha256 {
            if options.cancelled() {
                return Ok(CommitOutcome {
                    disposition: CommitDisposition::Cancelled,
                    operation: None,
                });
            }
            self.close_recovered_parent(&mut log, plan)?;
            return Ok(CommitOutcome {
                disposition: CommitDisposition::NoChange,
                operation: None,
            });
        }
        let _snapshot_guard = platform::directory_guard(&self.paths.data_root().join("snapshots"))?;
        let id = uuid::Uuid::new_v4().to_string();
        log.insert(&id, plan)?;
        options.notify(TransactionCheckpoint::Planned);
        let mut replacement_attempted = false;
        let result = self.execute(
            &mut log,
            &id,
            plan,
            &resolved.path,
            options,
            &mut replacement_attempted,
        );
        match result {
            Ok(disposition) => Ok(CommitOutcome {
                disposition,
                operation: Some(log.get(&id)?.record),
            }),
            Err(source) => {
                // 替换失败不代表文件一定保持原样，依据实际指纹决定是否需要恢复。
                let state = match read_config(&resolved.path) {
                    _ if !replacement_attempted => OperationState::Failed,
                    Ok(bytes) if fingerprint(&bytes) == plan.preview.source_sha256 => {
                        OperationState::Failed
                    }
                    _ => OperationState::RecoveryRequired,
                };
                let _ = log.state(&id, state, Some(source.code()));
                Err(TransactionError::OperationFailed {
                    operation_id: id,
                    source: Box::new(source),
                })
            }
        }
    }

    fn execute(
        &self,
        log: &mut OperationLog,
        id: &str,
        plan: &FileChangePlan,
        target: &Path,
        options: &mut TransactionOptions<'_>,
        replacement_attempted: &mut bool,
    ) -> Result<CommitDisposition, TransactionError> {
        if options.cancelled() {
            log.state(id, OperationState::Cancelled, None)?;
            return Ok(CommitDisposition::Cancelled);
        }
        self.preflight(plan, target, options)?;
        let snapshot_relative = format!("snapshots/{id}.bin");
        let snapshot_path = self.paths.data_root().join(&snapshot_relative);
        #[cfg(feature = "transaction-test-hooks")]
        if options.test_fault == Some(TransactionTestFault::SnapshotWrite) {
            return Err(io::Error::from_raw_os_error(112).into());
        }
        let mut snapshot = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&snapshot_path)?;
        snapshot.write_all(&plan.source)?;
        snapshot.sync_all()?;
        drop(snapshot);
        if fingerprint(&read_config(&snapshot_path)?) != plan.preview.source_sha256 {
            return Err(TransactionError::SnapshotInvalid);
        }
        let staging_name = format!(".mmcm-{id}.tmp");
        let staging_path = target
            .parent()
            .ok_or(TransactionError::InvalidRelativePath)?
            .join(&staging_name);
        log.prepare(id, &snapshot_relative, &staging_name)?;
        options.notify(TransactionCheckpoint::Prepared);
        if options.cancelled() {
            log.state(id, OperationState::Cancelled, None)?;
            return Ok(CommitDisposition::Cancelled);
        }
        let mut staged = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staging_path)?;
        let stage_result = (|| {
            staged.write_all(plan.preview.candidate_text.as_bytes())?;
            staged.sync_all()?;
            drop(staged);
            if fingerprint(&read_config(&staging_path)?) != plan.preview.candidate_sha256 {
                return Err(TransactionError::VerificationFailed);
            }
            log.state(id, OperationState::Applying, None)?;
            options.notify(TransactionCheckpoint::Applying);
            if options.cancelled() {
                log.state(id, OperationState::Cancelled, None)?;
                return Ok(CommitDisposition::Cancelled);
            }
            // 回调、暂存或其他进程可能改变文件，真正替换前必须重新验证。
            let rechecked = plan.root.resolve(&plan.relative_path)?;
            self.check_source(plan, &rechecked.path)?;
            #[cfg(feature = "transaction-test-hooks")]
            if options.test_fault == Some(TransactionTestFault::BeforeReplace) {
                return Err(io::Error::from_raw_os_error(5).into());
            }
            *replacement_attempted = true;
            platform::replace(target, &staging_path)?;
            options.notify(TransactionCheckpoint::Replaced);
            if fingerprint(&read_config(target)?) != plan.preview.candidate_sha256 {
                return Err(TransactionError::VerificationFailed);
            }
            if let Some(parent_id) = &plan.parent_operation_id {
                let parent = log.get(parent_id)?;
                if parent.record.state.is_pending() {
                    self.cleanup_staging(&parent)?;
                }
            }
            log.complete(id, plan.parent_operation_id.as_deref())?;
            options.notify(TransactionCheckpoint::Completed);
            Ok(CommitDisposition::Completed)
        })();
        // 只有成功创建过的暂存文件才由当前任务清理；中断时名称仍留在日志中。
        if staging_path.exists() {
            let _ = fs::remove_file(staging_path);
        }
        stage_result
    }

    fn preflight(
        &self,
        plan: &FileChangePlan,
        target: &Path,
        _options: &TransactionOptions<'_>,
    ) -> Result<(), TransactionError> {
        if fs::metadata(target)?.permissions().readonly() {
            return Err(TransactionError::ReadOnly);
        }
        OpenOptions::new().write(true).open(target)?;
        #[cfg(feature = "transaction-test-hooks")]
        if _options.test_fault == Some(TransactionTestFault::InsufficientSpace) {
            return Err(TransactionError::InsufficientSpace);
        }
        let parent = target
            .parent()
            .ok_or(TransactionError::InvalidRelativePath)?;
        let reserve = 256 * 1024;
        let source_size = plan.source.len() as u64;
        let candidate_size = plan.preview.candidate_text.len() as u64;
        let data_guard = platform::directory_guard(self.paths.data_root())?;
        let data_identity = platform::identity(&data_guard)?;
        if data_identity.split('-').next() == plan.root.identity.split('-').next() {
            if platform::available_space(parent)? < source_size + candidate_size + reserve {
                return Err(TransactionError::InsufficientSpace);
            }
        } else if platform::available_space(parent)? < candidate_size + reserve
            || platform::available_space(self.paths.data_root())? < source_size + reserve
        {
            return Err(TransactionError::InsufficientSpace);
        }
        Ok(())
    }

    fn check_source(&self, plan: &FileChangePlan, target: &Path) -> Result<(), TransactionError> {
        if let Some(identity) = &plan.source_identity
            && platform::identity(&fs::File::open(target)?)? != *identity
        {
            return Err(TransactionError::FileChanged);
        }
        if fingerprint(&read_config(target)?) != plan.preview.source_sha256 {
            return Err(TransactionError::FileChanged);
        }
        Ok(())
    }

    fn check_pending(
        &self,
        log: &OperationLog,
        plan: &FileChangePlan,
    ) -> Result<(), TransactionError> {
        self.check_pending_for(
            log,
            &plan.root.identity,
            plan.parent_operation_id.as_deref(),
        )
    }

    fn check_pending_for(
        &self,
        log: &OperationLog,
        root_identity: &str,
        parent_id: Option<&str>,
    ) -> Result<(), TransactionError> {
        let mut ancestors = HashSet::new();
        let mut current = parent_id.map(str::to_owned);
        while let Some(id) = current {
            if !ancestors.insert(id.clone()) {
                return Err(TransactionError::InvalidJournal);
            }
            current = log.get(&id)?.record.parent_operation_id;
        }
        if log.pending()?.iter().any(|operation| {
            operation.root_identity == root_identity && !ancestors.contains(&operation.record.id)
        }) {
            return Err(TransactionError::PendingRecovery);
        }
        Ok(())
    }

    fn root_for(&self, operation: &StoredOperation) -> Result<GameDirectory, TransactionError> {
        let id = uuid::Uuid::parse_str(&operation.record.id)
            .map_err(|_| TransactionError::InvalidJournal)?;
        if id.to_string() != operation.record.id {
            return Err(TransactionError::InvalidJournal);
        }
        let root = GameDirectory::open(Path::new(&operation.record.instance_root))?;
        if root.identity != operation.root_identity {
            return Err(TransactionError::RootChanged);
        }
        Ok(root)
    }

    fn snapshot(&self, operation: &StoredOperation) -> Result<Vec<u8>, TransactionError> {
        let _guard = platform::directory_guard(&self.paths.data_root().join("snapshots"))?;
        let id = uuid::Uuid::parse_str(&operation.record.id)
            .map_err(|_| TransactionError::InvalidJournal)?;
        if id.to_string() != operation.record.id {
            return Err(TransactionError::InvalidJournal);
        }
        let expected = format!("snapshots/{}.bin", operation.record.id);
        if operation.record.snapshot_relative_path.as_deref() != Some(&expected) {
            return Err(TransactionError::SnapshotInvalid);
        }
        let bytes = read_config(&self.paths.data_root().join(expected))
            .map_err(|_| TransactionError::SnapshotInvalid)?;
        if fingerprint(&bytes) != operation.record.source_sha256 {
            return Err(TransactionError::SnapshotInvalid);
        }
        Ok(bytes)
    }

    fn close_recovered_parent(
        &self,
        log: &mut OperationLog,
        plan: &FileChangePlan,
    ) -> Result<(), TransactionError> {
        if let Some(id) = &plan.parent_operation_id {
            let parent = log.get(id)?;
            if parent.record.state.is_pending() {
                // 显式回滚关闭中断操作，成功操作通过新的 restore 记录保留审计关系。
                self.cleanup_staging(&parent)?;
                log.state(id, OperationState::Cancelled, Some("RECOVERED"))?;
            }
        }
        Ok(())
    }

    fn cleanup_staging(&self, operation: &StoredOperation) -> Result<(), TransactionError> {
        if let Some(name) = &operation.staging_file_name {
            if name != &format!(".mmcm-{}.tmp", operation.record.id) {
                return Err(TransactionError::InvalidJournal);
            }
            let root = self.root_for(operation)?;
            let resolved = root.resolve(Path::new(&operation.record.relative_path))?;
            let staged = resolved
                .path
                .parent()
                .ok_or(TransactionError::InvalidRelativePath)?
                .join(name);
            if staged.exists() {
                // 该名称由操作 UUID 保留；显式取消也清理中断时尚未写完的暂存文件。
                read_config(&staged)?;
                fs::remove_file(staged)?;
            }
        }
        Ok(())
    }

    pub fn history(&self, limit: u32) -> Result<Vec<OperationRecord>, TransactionError> {
        OperationLog::open(&self.paths.database())?.recent(limit)
    }

    pub fn discard_unapplied(
        &self,
        operation_id: &str,
    ) -> Result<OperationRecord, TransactionError> {
        let operation = OperationLog::open(&self.paths.database())?.get(operation_id)?;
        let root = self.root_for(&operation)?;
        let resolved = root.resolve(Path::new(&operation.record.relative_path))?;
        let _instance = platform::DirectoryMutex::acquire("Instance", &root.identity)?;
        let _data = platform::data_mutex(self.paths.data_root())?;
        let mut log = OperationLog::open(&self.paths.database())?;
        self.check_pending_for(&log, &root.identity, Some(operation_id))?;
        let operation = log.get(operation_id)?;
        if !operation.record.state.is_pending()
            || fingerprint(&read_config(&resolved.path)?) != operation.record.source_sha256
        {
            return Err(TransactionError::RecoveryConflict);
        }
        self.cleanup_staging(&operation)?;
        log.state(
            operation_id,
            OperationState::Cancelled,
            Some("INTERRUPTED_OPERATION_DISCARDED"),
        )?;
        Ok(log.get(operation_id)?.record)
    }

    // 查询真实文件与日志的对应关系；发现已替换但未完成的操作时不补记为成功。
    pub fn inspect_pending(&self) -> Result<Vec<RecoveryInspection>, TransactionError> {
        let _lease = platform::data_mutex(self.paths.data_root()).map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                TransactionError::DataBusy
            } else {
                error.into()
            }
        })?;
        let mut log = OperationLog::open(&self.paths.database())?;
        let mut results = Vec::new();
        for mut operation in log.pending()? {
            let actual = self.root_for(&operation).and_then(|root| {
                let _instance = platform::DirectoryMutex::acquire("Instance", &root.identity)
                    .map_err(|error| {
                        if error.kind() == io::ErrorKind::WouldBlock {
                            TransactionError::InstanceBusy
                        } else {
                            error.into()
                        }
                    })?;
                let resolved = root.resolve(Path::new(&operation.record.relative_path))?;
                read_config(&resolved.path)
            });
            let status = match actual {
                Ok(bytes) if fingerprint(&bytes) == operation.record.source_sha256 => {
                    RecoveryStatus::OriginalPresent
                }
                Ok(bytes) if fingerprint(&bytes) == operation.record.candidate_sha256 => {
                    RecoveryStatus::Applied
                }
                Ok(_) => RecoveryStatus::ExternalChange,
                Err(TransactionError::RootChanged) => RecoveryStatus::RootChanged,
                Err(TransactionError::InstanceBusy) => RecoveryStatus::Busy,
                Err(TransactionError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                    RecoveryStatus::Missing
                }
                Err(_) => RecoveryStatus::Unavailable,
            };
            let snapshot_valid = self.snapshot(&operation).is_ok();
            if status != RecoveryStatus::Busy
                && operation.record.state != OperationState::RecoveryRequired
            {
                log.state(
                    &operation.record.id,
                    OperationState::RecoveryRequired,
                    Some("INTERRUPTED_OPERATION"),
                )?;
                operation.record.state = OperationState::RecoveryRequired;
                operation.record.error_code = Some("INTERRUPTED_OPERATION".to_owned());
            }
            results.push(RecoveryInspection {
                operation: operation.record,
                status,
                snapshot_valid,
            });
        }
        Ok(results)
    }
}
