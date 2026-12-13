use super::scan;
use crate::{
    adapters::config,
    domain::*,
    storage::{self, GameDirectory, PortablePaths, platform},
};
use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};
use std::io::Read;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub use crate::storage::file_errors::InstanceError;

#[derive(Clone)]
pub struct InstanceService {
    paths: PortablePaths,
    jobs: Arc<Mutex<VecDeque<Job>>>,
}
struct Job {
    task: ScanTask,
    physical_identity: String,
    cancel: Arc<AtomicBool>,
}

impl InstanceService {
    pub fn open(paths: PortablePaths) -> Result<Self, InstanceError> {
        storage::initialize_database(&paths.database())?;
        Ok(Self {
            paths,
            jobs: Arc::new(Mutex::new(VecDeque::new())),
        })
    }

    fn connection(&self) -> Result<Connection, InstanceError> {
        let connection = Connection::open(self.paths.database())?;
        connection.busy_timeout(Duration::from_secs(3))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        Ok(connection)
    }

    pub fn add(&self, root: &Path, name: &str) -> Result<InstanceRecord, InstanceError> {
        validate_name(name)?;
        let game = GameDirectory::open(root)?;
        let environment = scan::detect_environment(&game, &AtomicBool::new(false))?;
        let id = uuid::Uuid::new_v4().to_string();
        {
            let _lease = platform::data_mutex(self.paths.data_root())?;
            let connection = self.connection()?;
            let count: u32 =
                connection.query_row("SELECT COUNT(*) FROM instances", [], |r| r.get(0))?;
            if count >= 200 {
                return Err(InstanceError::Limit);
            }
            connection.execute("INSERT INTO instances(id,name,game_directory,physical_identity,environment) VALUES(?1,?2,?3,?4,?5)",
                params![id, name.trim(), game.path().to_str().ok_or(InstanceError::InvalidInput)?, game.identity, json(&environment)?])?;
        }
        self.get(&id)
    }

    pub fn list(&self) -> Result<Vec<InstanceRecord>, InstanceError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare("SELECT id,name,game_directory,physical_identity,environment,scanned_at,report,read_only FROM instances ORDER BY name,id LIMIT 201")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, bool>(7)?,
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            let (
                id,
                name,
                game_directory,
                physical_identity,
                environment,
                scanned_at,
                report,
                read_only,
            ) = row?;
            let report: Option<ScanReport> = report.as_deref().map(parse).transpose()?;
            records.push(InstanceRecord {
                read_only,
                id,
                name,
                game_directory: display_path(&game_directory),
                physical_identity,
                environment: parse(&environment)?,
                shared_instance_ids: Vec::new(),
                scanned_at,
                artifact_count: report.as_ref().map_or(0, |r| r.artifact_count),
                config_count: report.as_ref().map_or(0, |r| r.config_count),
                warning_count: report.as_ref().map_or(0, |r| r.warnings.len() as u32),
            });
        }
        if records.len() > 200 {
            return Err(InstanceError::Limit);
        }
        let identities = records
            .iter()
            .map(|v| (v.id.clone(), v.physical_identity.clone()))
            .collect::<Vec<_>>();
        for record in &mut records {
            record.shared_instance_ids = identities
                .iter()
                .filter(|(id, physical)| id != &record.id && physical == &record.physical_identity)
                .map(|(id, _)| id.clone())
                .collect();
        }
        Ok(records)
    }

    pub fn get(&self, id: &str) -> Result<InstanceRecord, InstanceError> {
        validate_id(id)?;
        self.list()?
            .into_iter()
            .find(|v| v.id == id)
            .ok_or(InstanceError::NotFound)
    }

    pub fn update(
        &self,
        id: &str,
        name: &str,
        mut environment: InstanceEnvironment,
    ) -> Result<InstanceRecord, InstanceError> {
        validate_id(id)?;
        validate_name(name)?;
        for value in [&environment.minecraft_version, &environment.loader_version]
            .into_iter()
            .flatten()
        {
            if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
                return Err(InstanceError::InvalidInput);
            }
        }
        if environment.manual {
            environment.evidence =
                vec![ui_text!("errors.manualCorrectionRegisterOnlyWithoutInstallingOr").into()];
        } else {
            environment =
                scan::detect_environment(&self.game(&self.get(id)?)?, &AtomicBool::new(false))?;
        }
        {
            let _lease = platform::data_mutex(self.paths.data_root())?;
            if self.connection()?.execute(
                "UPDATE instances SET name=?2,environment=?3 WHERE id=?1",
                params![id, name.trim(), json(&environment)?],
            )? == 0
            {
                return Err(InstanceError::NotFound);
            }
        }
        self.get(id)
    }

    // 删除的只是管理关联，所有游戏文件保持原样。
    pub fn remove(&self, id: &str) -> Result<(), InstanceError> {
        validate_id(id)?;
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs
            .iter()
            .any(|job| job.task.instance_id == id && job.task.state == ScanState::Running)
        {
            return Err(InstanceError::Busy);
        }
        let _lease = platform::data_mutex(self.paths.data_root())?;
        if self
            .connection()?
            .execute("DELETE FROM instances WHERE id=?1", [id])?
            == 0
        {
            return Err(InstanceError::NotFound);
        }
        Ok(())
    }

    fn game(&self, instance: &InstanceRecord) -> Result<GameDirectory, InstanceError> {
        let game = GameDirectory::open(Path::new(&instance.game_directory))?;
        if game.identity != instance.physical_identity {
            return Err(InstanceError::RootChanged);
        }
        Ok(game)
    }

    // 最多两个后台线程；同一物理根不可重复扫描，终态仅保留最近 32 个。
    pub fn start_scan(
        &self,
        id: &str,
        finished: impl FnOnce(ScanTask) + Send + 'static,
    ) -> Result<ScanTask, InstanceError> {
        let instance = self.get(id)?;
        let game = self.game(&instance)?;
        let task = ScanTask {
            id: uuid::Uuid::new_v4().to_string(),
            instance_id: id.into(),
            state: ScanState::Running,
            phase: "environment".into(),
            processed: 0,
            total: 0,
            report: None,
            error_code: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if jobs
                .iter()
                .filter(|job| job.task.state == ScanState::Running)
                .count()
                >= 2
                || jobs.iter().any(|job| {
                    job.task.state == ScanState::Running && job.physical_identity == game.identity
                })
            {
                return Err(InstanceError::Busy);
            }
            while jobs.len() >= 32 {
                if let Some(index) = jobs
                    .iter()
                    .position(|job| job.task.state != ScanState::Running)
                {
                    jobs.remove(index);
                } else {
                    return Err(InstanceError::Busy);
                }
            }
            jobs.push_back(Job {
                task: task.clone(),
                physical_identity: game.identity.clone(),
                cancel: cancel.clone(),
            });
        }
        let service = self.clone();
        let worker_task = task.clone();
        let spawn = std::thread::Builder::new()
            .name("mmcm-readonly-scan".into())
            .spawn(move || {
                let output = scan::scan(&game, &cancel, |phase, processed, total| {
                    let mut jobs = service.jobs.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(job) = jobs.iter_mut().find(|job| job.task.id == worker_task.id) {
                        job.task.phase = phase.into();
                        job.task.processed = processed;
                        job.task.total = total;
                    }
                });
                let terminal = {
                    let mut jobs = service.jobs.lock().unwrap_or_else(|e| e.into_inner());
                    let job = jobs
                        .iter_mut()
                        .find(|job| job.task.id == worker_task.id)
                        .expect("活动任务不会被淘汰");
                    // 取消与提交使用同一把锁；取消成功后不会发布半份新索引。
                    let result = output.and_then(|output| {
                        scan::check_cancel(&cancel)?;
                        service.save_scan(&instance.id, &game, &output)?;
                        Ok(output.report)
                    });
                    match result {
                        Ok(report) => {
                            job.task.state = ScanState::Completed;
                            job.task.report = Some(report);
                            job.task.phase = "completed".into();
                        }
                        Err(InstanceError::Cancelled) => {
                            job.task.state = ScanState::Cancelled;
                            job.task.phase = "cancelled".into();
                        }
                        Err(error) => {
                            job.task.state = ScanState::Failed;
                            job.task.error_code = Some(error.code().into());
                        }
                    }
                    job.task.clone()
                };
                finished(terminal);
            });
        if let Err(error) = spawn {
            self.jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|job| job.task.id != task.id);
            return Err(error.into());
        }
        Ok(task)
    }

    pub fn task(&self, id: &str) -> Result<ScanTask, InstanceError> {
        validate_id(id)?;
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|job| job.task.id == id)
            .map(|job| job.task.clone())
            .ok_or(InstanceError::NotFound)
    }

    pub fn cancel(&self, id: &str) -> Result<bool, InstanceError> {
        validate_id(id)?;
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let job = jobs
            .iter()
            .find(|job| job.task.id == id)
            .ok_or(InstanceError::NotFound)?;
        if job.task.state != ScanState::Running {
            return Ok(false);
        }
        job.cancel.store(true, Ordering::Relaxed);
        Ok(true)
    }

    fn save_scan(
        &self,
        id: &str,
        game: &GameDirectory,
        output: &scan::ScanOutput,
    ) -> Result<(), InstanceError> {
        let _guard = platform::directory_guard(game.path())?;
        if GameDirectory::open(game.path())?.identity != game.identity {
            return Err(InstanceError::RootChanged);
        }
        let _lease = platform::data_mutex(self.paths.data_root())?;
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let current: String = transaction.query_row(
            "SELECT environment FROM instances WHERE id=?1",
            [id],
            |row| row.get(0),
        )?;
        let current: InstanceEnvironment = parse(&current)?;
        let environment = if current.manual {
            current
        } else {
            output.report.detected_environment.clone()
        };
        transaction.execute("DELETE FROM scanned_mods WHERE instance_id=?1", [id])?;
        transaction.execute("DELETE FROM scanned_configs WHERE instance_id=?1", [id])?;
        for artifact in &output.mods {
            let summary = ModSummary {
                enabled: artifact.enabled,
                id: artifact.id.clone(),
                relative_path: artifact.relative_path.clone(),
                names: artifact
                    .mods
                    .iter()
                    .filter(|m| m.nested_path.is_none())
                    .map(|m| m.name.clone())
                    .collect(),
                mod_ids: artifact.mods.iter().map(|m| m.id.clone()).collect(),
                versions: artifact
                    .mods
                    .iter()
                    .filter(|m| m.nested_path.is_none())
                    .filter_map(|m| m.version.clone())
                    .collect(),
                declaration_count: artifact.mods.len() as u32,
                nested_count: artifact
                    .mods
                    .iter()
                    .filter(|m| m.nested_path.is_some())
                    .count() as u32,
                issues: artifact.issues.clone(),
            };
            let search = format!(
                "{} {} {}",
                summary.relative_path,
                summary.names.join(" "),
                summary.mod_ids.join(" ")
            )
            .to_lowercase();
            transaction.execute(
                "INSERT INTO scanned_mods VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    id,
                    artifact.id,
                    artifact.relative_path,
                    search,
                    json(&summary)?,
                    json(artifact)?
                ],
            )?;
        }
        for config in &output.configs {
            transaction.execute(
                "INSERT INTO scanned_configs VALUES(?1,?2,?3,?4)",
                params![id, config.id, config.relative_path, json(config)?],
            )?;
        }
        transaction.execute("UPDATE instances SET environment=?2,scanned_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),report=?3 WHERE id=?1", params![id, json(&environment)?, json(&output.report)?])?;
        transaction.commit()?;
        Ok(())
    }

    pub fn mods(
        &self,
        id: &str,
        search: &str,
        offset: u32,
        limit: u32,
    ) -> Result<ModPage, InstanceError> {
        self.mods_filtered(id, search, offset, limit, &ModListFilter::default())
    }

    pub fn mods_filtered(
        &self,
        id: &str,
        search: &str,
        offset: u32,
        limit: u32,
        filter: &ModListFilter,
    ) -> Result<ModPage, InstanceError> {
        self.get(id)?;
        validate_page(search, offset, limit)?;
        let connection = self.connection()?;
        let loader = filter
            .loader
            .map(|v| json(&v))
            .transpose()?
            .map(|v| v.trim_matches('"').to_owned());
        // 筛选与分页在索引内完成，不读取所有详情或 JAR。
        let predicate = "instance_id=?1 AND instr(search_text,?2)>0 AND (?3 IS NULL OR COALESCE(json_extract(summary,'$.enabled'),1)=?3) AND (?4 IS NULL OR (json_array_length(summary,'$.issues')>0)=?4) AND (?5 IS NULL OR (?5='unknown' AND json_array_length(detail,'$.mods')=0) OR EXISTS(SELECT 1 FROM json_each(detail,'$.mods') m WHERE json_extract(m.value,'$.loader')=?5 AND json_extract(m.value,'$.nestedPath') IS NULL))";
        let total = connection.query_row(
            &format!("SELECT COUNT(*) FROM scanned_mods WHERE {predicate}"),
            params![
                id,
                search.to_lowercase(),
                filter.enabled,
                filter.warnings,
                loader
            ],
            |row| row.get(0),
        )?;
        let mut statement = connection.prepare(&format!("SELECT summary FROM scanned_mods WHERE {predicate} ORDER BY relative_path LIMIT ?6 OFFSET ?7"))?;
        let items = read_rows(
            &mut statement,
            params![
                id,
                search.to_lowercase(),
                filter.enabled,
                filter.warnings,
                loader,
                limit,
                offset
            ],
        )?;
        Ok(ModPage { items, total })
    }

    pub fn mod_detail(&self, id: &str, artifact: &str) -> Result<ModArtifact, InstanceError> {
        self.get(id)?;
        validate_id(artifact)?;
        let text = self
            .connection()?
            .query_row(
                "SELECT detail FROM scanned_mods WHERE instance_id=?1 AND id=?2",
                params![id, artifact],
                |row| row.get::<_, String>(0),
            )
            .map_err(not_found)?;
        parse(&text)
    }

    pub fn configs(
        &self,
        id: &str,
        search: &str,
        offset: u32,
        limit: u32,
    ) -> Result<ConfigPage, InstanceError> {
        self.get(id)?;
        validate_page(search, offset, limit)?;
        let connection = self.connection()?;
        let total = connection.query_row("SELECT COUNT(*) FROM scanned_configs WHERE instance_id=?1 AND instr(lower(relative_path),?2)>0", params![id, search.to_lowercase()], |row| row.get(0))?;
        let mut statement = connection.prepare("SELECT detail FROM scanned_configs WHERE instance_id=?1 AND instr(lower(relative_path),?2)>0 ORDER BY relative_path LIMIT ?3 OFFSET ?4")?;
        let items = read_rows(
            &mut statement,
            params![id, search.to_lowercase(), limit, offset],
        )?;
        Ok(ConfigPage { items, total })
    }

    pub fn config_detail(
        &self,
        id: &str,
        document: &str,
    ) -> Result<ConfigInspection, InstanceError> {
        let game = self.game(&self.get(id)?)?;
        validate_id(document)?;
        let text = self
            .connection()?
            .query_row(
                "SELECT detail FROM scanned_configs WHERE instance_id=?1 AND id=?2",
                params![id, document],
                |row| row.get::<_, String>(0),
            )
            .map_err(not_found)?;
        let summary: ConfigSummary = parse(&text)?;
        let path = PathBuf::from(&summary.relative_path);
        if !(path.starts_with("config") || path.starts_with("defaultconfigs")) {
            return Err(InstanceError::UnsafePath);
        }
        let resolved = game.resolve(&path)?;
        let mut bytes = Vec::new();
        scan::open_read(&resolved.path)?
            .take(config::MAX_CONFIG_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > config::MAX_CONFIG_BYTES {
            return Err(config::ConfigError::ResourceLimit.into());
        }
        Ok(config::inspect(
            scan::config_format(&summary.relative_path),
            &bytes,
        ))
    }

    pub fn report(&self, id: &str) -> Result<Option<ScanReport>, InstanceError> {
        self.get(id)?;
        let text = self.connection()?.query_row(
            "SELECT report FROM instances WHERE id=?1",
            [id],
            |row| row.get::<_, Option<String>>(0),
        )?;
        text.as_deref().map(parse).transpose()
    }

    pub fn set_read_only(
        &self,
        id: &str,
        read_only: bool,
    ) -> Result<InstanceRecord, InstanceError> {
        validate_id(id)?;
        {
            let _lease = platform::data_mutex(self.paths.data_root())?;
            if self.connection()?.execute(
                "UPDATE instances SET read_only=?2 WHERE id=?1",
                params![id, read_only],
            )? == 0
            {
                return Err(InstanceError::NotFound);
            }
        }
        self.get(id)
    }

    pub fn scan_running(&self, physical_identity: &str) -> bool {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|j| j.physical_identity == physical_identity && j.task.state == ScanState::Running)
    }
    pub fn latest_scan(&self, physical_identity: &str) -> Option<ScanTask> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .rev()
            .find(|job| job.physical_identity == physical_identity)
            .map(|job| job.task.clone())
    }

    // 在已登记的配置项上进行内存预览，不创建事务、快照或游戏文件。
    pub fn preview_config(
        &self,
        id: &str,
        document: &str,
        expected_sha256: &str,
        edits: &[ConfigEdit],
    ) -> Result<ConfigPatchPreview, InstanceError> {
        let inspection = self.config_detail(id, document)?;
        if inspection.source_sha256 != expected_sha256 {
            return Err(InstanceError::ConfigChanged);
        }
        let text = inspection.text.ok_or(InstanceError::InvalidInput)?;
        Ok(config::preview_patch(
            inspection.format,
            text.as_bytes(),
            edits,
        )?)
    }
}

fn json(value: &impl Serialize) -> Result<String, InstanceError> {
    Ok(serde_json::to_string(value)?)
}
fn parse<T: DeserializeOwned>(text: &str) -> Result<T, InstanceError> {
    Ok(serde_json::from_str(text)?)
}
fn validate_id(id: &str) -> Result<(), InstanceError> {
    if uuid::Uuid::parse_str(id).is_err() {
        Err(InstanceError::InvalidInput)
    } else {
        Ok(())
    }
}
fn validate_name(name: &str) -> Result<(), InstanceError> {
    if name.trim().is_empty() || name.len() > 240 || name.chars().any(char::is_control) {
        Err(InstanceError::InvalidInput)
    } else {
        Ok(())
    }
}
fn validate_page(search: &str, offset: u32, limit: u32) -> Result<(), InstanceError> {
    if search.len() > 256 || offset > 1000000 || !(1..=100).contains(&limit) {
        Err(InstanceError::InvalidInput)
    } else {
        Ok(())
    }
}
fn not_found(error: rusqlite::Error) -> InstanceError {
    match error {
        rusqlite::Error::QueryReturnedNoRows => InstanceError::NotFound,
        error => error.into(),
    }
}
fn read_rows<T: DeserializeOwned>(
    statement: &mut rusqlite::Statement<'_>,
    params: impl rusqlite::Params,
) -> Result<Vec<T>, InstanceError> {
    statement
        .query_map(params, |row| row.get::<_, String>(0))?
        .map(|row| parse(&row?))
        .collect()
}
fn display_path(path: &str) -> String {
    path.strip_prefix("\\\\?\\").unwrap_or(path).to_owned()
}
