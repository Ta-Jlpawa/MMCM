//! 主目录存储：格式升级与写锁在此收口，调用者不能无锁保存旧快照。
use super::{PortablePaths, platform};
use crate::domain::*;
use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const FORMAT: u32 = 1;
type Result<T> = std::result::Result<T, CommandError>;
struct Document<T> {
    format_version: u32,
    catalog: T,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDiagnostics {
    pub work: super::diagnostics::WorkDiagnostics,
    pub capacity: super::diagnostics::CacheCapacity,
    pub reads: u64,
    pub read_micros: u64,
    pub writes: u64,
    pub write_micros: u64,
    pub json_bytes: u64,
    pub busy_conflicts: u64,
    pub cache: super::diagnostics::CacheDiagnostics,
}
#[derive(Clone)]
pub struct CatalogStore {
    paths: PortablePaths,
    metrics: Arc<Mutex<CatalogDiagnostics>>,
}
pub struct CatalogWrite<'a> {
    store: &'a CatalogStore,
    _lease: (fs::File, platform::DirectoryMutex),
}
impl CatalogStore {
    pub fn new(paths: PortablePaths) -> Self {
        Self {
            paths,
            metrics: Arc::default(),
        }
    }
    fn connection(&self) -> Result<Connection> {
        let c = Connection::open(self.paths.database())?;
        c.busy_timeout(Duration::from_secs(3))?;
        Ok(c)
    }
    fn document<T: DeserializeOwned>(&self) -> Result<Option<Document<T>>> {
        let now = Instant::now();
        // 格式版本独立保存，避免 serde flatten 缓冲整份目录后再次解析。
        let (raw,version): (Option<String>,Option<String>) = self.connection()?.query_row(
            "SELECT (SELECT value FROM app_metadata WHERE key='designv1'),(SELECT value FROM app_metadata WHERE key='designv1-format')",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let format_version = version
            .map(|v| {
                v.parse::<u32>().map_err(|_| {
                    CommandError::new("invalidData", ui_text!("errors.invalidCatalogVersion"))
                })
            })
            .transpose()?
            .unwrap_or(0);
        if format_version > FORMAT {
            return Err(CommandError::new(
                "unsupportedCatalogFormat",
                ui_text!("errors.newerCatalogFormatExistingDataUnchanged"),
            ));
        }
        let document = raw
            .as_ref()
            .map(|r| {
                serde_json::from_str(r).map(|catalog| Document {
                    format_version,
                    catalog,
                })
            })
            .transpose()?;
        let mut metrics = self.metrics.lock().unwrap();
        metrics.reads += 1;
        metrics.read_micros += now.elapsed().as_micros() as u64;
        metrics.json_bytes = raw.as_ref().map_or(0, |s| s.len() as u64);
        Ok(document)
    }
    pub fn snapshot(&self) -> Result<LibraryCatalog> {
        self.read_snapshot()
    }
    fn read_snapshot<T: DeserializeOwned>(&self) -> Result<T> {
        self.document()?.map(|d| d.catalog).ok_or_else(|| {
            CommandError::new("catalogMissing", ui_text!("errors.catalogNotInitialized"))
        })
    }
    pub fn write(&self) -> Result<CatalogWrite<'_>> {
        let lease = platform::data_mutex(self.paths.data_root()).map_err(|e| {
            let error = CommandError::from(e);
            if error.code == "busy" {
                self.metrics.lock().unwrap().busy_conflicts += 1;
            }
            error
        })?;
        Ok(CatalogWrite {
            store: self,
            _lease: lease,
        })
    }
    pub fn diagnostics(&self) -> CatalogDiagnostics {
        let mut metrics = self.metrics.lock().unwrap().clone();
        metrics.cache = super::diagnostics::cache_diagnostics();
        metrics.work = super::diagnostics::work_diagnostics();
        metrics.capacity = super::diagnostics::cache_capacity(self.paths.data_root());
        metrics
    }
    pub fn directories(&self) -> Result<InstanceDirectorySnapshot> {
        // 忽略模组库和分组字段，只为实例登记信息分配内存。
        self.read_snapshot()
    }
    pub fn group(&self, id: &str) -> Result<Option<ModGroup>> {
        Ok(self.snapshot()?.groups.into_iter().find(|g| g.id == id))
    }
    pub fn recent_record(&self, id: &str) -> Result<Option<AppendRecord>> {
        Ok(self.snapshot()?.recent_appends.remove(id))
    }
    pub(crate) fn record_migration(
        &self,
        target: &MigrationRecordTargets,
        record: AppendRecord,
    ) -> Result<ChangeScope> {
        let write = self.write()?;
        let mut c = write.snapshot()?;
        let directories = InstanceDirectorySnapshot {
            revision: c.revision,
            instances: c.instances.clone(),
            game_roots: c.game_roots.clone(),
        };
        if location(&directories, &target.source_id, target.source_mode)?.identity
            != target.source_identity
            || location(&directories, &target.target_id, target.target_mode)?.identity
                != target.target_identity
        {
            return Err(CommandError::new(
                "sourceChanged",
                ui_text!("errors.instanceOrDataFolderChangedRecheck"),
            ));
        }
        let mut affected = vec![];
        for i in &directories.instances {
            let default_root = if directories
                .game_roots
                .iter()
                .any(|r| !r.isolated && r.instance_ids.contains(&i.id))
            {
                MigrationRoot::GameRoot
            } else {
                MigrationRoot::Instance
            };
            if i.id == target.target_id
                || (target.moving && i.id == target.source_id)
                || location(&directories, &i.id, default_root).is_ok_and(|r| {
                    r.identity == target.target_identity
                        || (target.moving && r.identity == target.source_identity)
                })
            {
                c.recent_appends.insert(i.id.clone(), record.clone());
                affected.push(i.id.clone());
            }
        }
        let revision = c.revision;
        c.revision += 1;
        write.commit(revision, &c)?;
        Ok(ChangeScope {
            revision: Some(c.revision),
            instance_ids: affected,
            catalog: true,
            ..Default::default()
        })
    }
}
pub(crate) struct MigrationRecordTargets {
    pub source_id: String,
    pub source_mode: MigrationRoot,
    pub source_identity: String,
    pub target_id: String,
    pub target_mode: MigrationRoot,
    pub target_identity: String,
    pub moving: bool,
}
pub(crate) fn location(
    c: &InstanceDirectorySnapshot,
    id: &str,
    mode: MigrationRoot,
) -> Result<super::GameDirectory> {
    let instance =
        c.instances.iter().find(|i| i.id == id).ok_or_else(|| {
            CommandError::new("notFound", ui_text!("errors.instanceRemovedDetail"))
        })?;
    let directory = match mode {
        MigrationRoot::Instance => &instance.directory,
        MigrationRoot::GameRoot => {
            &c.game_roots
                .iter()
                .find(|r| r.instance_ids.iter().any(|v| v == id))
                .ok_or_else(|| {
                    CommandError::new("notFound", ui_text!("errors.instanceHasNoGameRoot"))
                })?
                .directory
        }
    };
    Ok(super::GameDirectory::open(std::path::Path::new(directory))?)
}
impl CatalogWrite<'_> {
    pub fn initialize(&self, initial: LibraryCatalog) -> Result<()> {
        match self.store.document()? {
            None => self.persist(&initial),
            Some(d) if d.format_version < FORMAT => {
                let folder = self.store.paths.data_root().join("schema-backups");
                fs::create_dir_all(&folder)?;
                let _guard = platform::directory_guard(&folder)?;
                let path = folder.join(format!(
                    "mmcm-catalog-{}-{}.db",
                    d.format_version,
                    uuid::Uuid::new_v4()
                ));
                let source = self.store.connection()?;
                let mut destination = Connection::open(&path)?;
                {
                    let backup = rusqlite::backup::Backup::new(&source, &mut destination)?;
                    if !matches!(backup.step(-1)?, rusqlite::backup::StepResult::Done) {
                        return Err(CommandError::new(
                            "busy",
                            ui_text!("errors.catalogUpgradeBackupIncomplete"),
                        ));
                    }
                }
                drop(destination);
                fs::OpenOptions::new().write(true).open(path)?.sync_all()?;
                self.persist(&d.catalog)
            }
            Some(_) => Ok(()),
        }
    }
    pub fn snapshot(&self) -> Result<LibraryCatalog> {
        self.store.snapshot()
    }
    pub fn commit(&self, expected: u32, catalog: &LibraryCatalog) -> Result<()> {
        if self.snapshot()?.revision != expected {
            return Err(CommandError::new(
                "stalePlan",
                ui_text!("errors.catalogRevisionChangedPrepareAgain"),
            ));
        }
        self.persist(catalog)
    }
    fn persist(&self, catalog: &LibraryCatalog) -> Result<()> {
        let now = Instant::now();
        let mut catalog = std::borrow::Cow::Borrowed(catalog);
        if catalog
            .recent_appends
            .keys()
            .any(|id| !catalog.instances.iter().any(|i| &i.id == id))
        {
            let catalog = catalog.to_mut();
            catalog
                .recent_appends
                .retain(|id, _| catalog.instances.iter().any(|i| &i.id == id));
        }
        let raw = serde_json::to_string(catalog.as_ref())?;
        let mut connection = self.store.connection()?;
        let transaction = connection.transaction()?;
        transaction.execute("INSERT INTO app_metadata(key,value) VALUES('designv1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![raw])?;
        transaction.execute("INSERT INTO app_metadata(key,value) VALUES('designv1-format',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[FORMAT.to_string()])?;
        transaction.commit()?;
        let mut metrics = self.store.metrics.lock().unwrap();
        metrics.writes += 1;
        metrics.write_micros += now.elapsed().as_micros() as u64;
        metrics.json_bytes = raw.len() as u64;
        Ok(())
    }
}
