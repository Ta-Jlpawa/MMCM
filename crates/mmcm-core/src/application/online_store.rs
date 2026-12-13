//! 内容关联与查询缓存分开保存；清理查询缓存不会删除人工项目确认。
use crate::storage::diagnostics as perf;
use crate::{domain::*, storage::PortablePaths};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub struct OnlineStore {
    cache: Connection,
    main: Connection,
}
impl OnlineStore {
    pub fn initialize(paths: &PortablePaths) -> Result<(), String> {
        let store = Self::connect(paths)?;
        store.cache.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS cache_v1(key TEXT PRIMARY KEY, value TEXT NOT NULL, updated INTEGER NOT NULL); CREATE TABLE IF NOT EXISTS revision_v1(id INTEGER PRIMARY KEY CHECK(id=1),value INTEGER NOT NULL); INSERT OR IGNORE INTO revision_v1 VALUES(1,0);").map_err(|e|e.to_string())
    }
    pub fn open(paths: &PortablePaths) -> Result<Self, String> {
        if !paths.data_root().join("online-cache.sqlite3").exists() {
            Self::initialize(paths)?;
        }
        Self::connect(paths)
    }
    fn connect(paths: &PortablePaths) -> Result<Self, String> {
        perf::count(&perf::ONLINE_CONNECTIONS, 2);
        let cache = Connection::open(paths.data_root().join("online-cache.sqlite3"))
            .map_err(|e| e.to_string())?;
        let main = Connection::open(paths.database()).map_err(|e| e.to_string())?;
        for c in [&cache, &main] {
            c.busy_timeout(Duration::from_secs(3))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self { cache, main })
    }
    pub fn get_many<T: DeserializeOwned>(
        &self,
        keys: &[String],
    ) -> Result<std::collections::BTreeMap<String, T>, String> {
        let mut result = std::collections::BTreeMap::new();
        for batch in keys.chunks(500) {
            let sql = format!(
                "SELECT key,value FROM cache_v1 WHERE key IN ({})",
                vec!["?"; batch.len()].join(",")
            );
            perf::count(&perf::CACHE_READS, 1);
            let mut statement = self.cache.prepare_cached(&sql).map_err(|e| e.to_string())?;
            let rows = statement
                .query_map(rusqlite::params_from_iter(batch), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (key, raw) = row.map_err(|e| e.to_string())?;
                if let Ok(value) = serde_json::from_str(&raw) {
                    result.insert(key, value);
                }
            }
        }
        Ok(result)
    }
    pub fn put_many<T: Serialize>(&self, values: &[(String, T)]) -> Result<(), String> {
        if values.is_empty() {
            return Ok(());
        }
        let values = values
            .iter()
            .map(|(key, value)| {
                Ok((
                    key,
                    serde_json::to_string(value).map_err(|e| e.to_string())?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let tx = self
            .cache
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let mut changed = std::collections::BTreeSet::new();
        for (key, raw) in values {
            if let Some(hash) = key.strip_prefix("file:").or_else(|| {
                key.strip_prefix("platform-file:")
                    .and_then(|v| v.split_once(':').map(|(_, h)| h))
            }) {
                let old: Option<String> = tx
                    .query_row("SELECT value FROM cache_v1 WHERE key=?1", [key], |r| {
                        r.get(0)
                    })
                    .optional()
                    .map_err(|e| e.to_string())?;
                if old.as_deref().map(semantic_record) != Some(semantic_record(&raw)) {
                    changed.insert(hash.to_owned());
                }
            }
            tx.execute("INSERT INTO cache_v1 VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated=excluded.updated",params![key,raw,now() as i64]).map_err(|e|e.to_string())?;
        }
        if !changed.is_empty() {
            tx.execute("UPDATE revision_v1 SET value=value+1 WHERE id=1", [])
                .map_err(|e| e.to_string())?;
            for hash in changed {
                tx.execute("INSERT INTO cache_v1(key,value,updated) SELECT ?1,CAST(value AS TEXT),?2 FROM revision_v1 WHERE id=1 ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated=excluded.updated",params![format!("content:{hash}"),now() as i64]).map_err(|e|e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }
    pub fn info_many(
        &self,
        hashes: &[String],
    ) -> Result<std::collections::BTreeMap<String, FileOnlineInfo>, String> {
        let mut raw = self.get_many::<FileOnlineInfo>(
            &hashes
                .iter()
                .map(|h| format!("file:{h}"))
                .collect::<Vec<_>>(),
        )?;
        let mut bindings = std::collections::BTreeMap::new();
        for batch in hashes.chunks(500) {
            let sql = format!(
                "SELECT key,value FROM app_metadata WHERE key IN ({})",
                vec!["?"; batch.len()].join(",")
            );
            let mut statement = self.main.prepare_cached(&sql).map_err(|e| e.to_string())?;
            let rows = statement
                .query_map(
                    rusqlite::params_from_iter(batch.iter().map(|h| format!("online-binding:{h}"))),
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (k, v) = row.map_err(|e| e.to_string())?;
                bindings.insert(k, v);
            }
        }
        let platform_keys: Vec<_> = hashes
            .iter()
            .filter_map(|h| {
                bindings
                    .get(&format!("online-binding:{h}"))
                    .map(|b| (h, decode_binding(b)))
            })
            .map(|(h, p)| format!("platform-file:{}:{h}", p.platform.key()))
            .collect();
        let mut platform_info = self.get_many::<FileOnlineInfo>(&platform_keys)?;
        let mut result = std::collections::BTreeMap::new();
        for hash in hashes {
            let binding = bindings
                .remove(&format!("online-binding:{hash}"))
                .map(|v| decode_binding(&v));
            let mut info = binding
                .as_ref()
                .and_then(|p| {
                    platform_info.remove(&format!("platform-file:{}:{hash}", p.platform.key()))
                })
                .or_else(|| raw.remove(&format!("file:{hash}")));
            if let Some(i) = info.as_mut() {
                i.manual = false;
            }
            apply_binding(hash, &mut info, binding);
            if let Some(info) = info {
                result.insert(hash.clone(), info);
            }
        }
        Ok(result)
    }
    pub fn get<T: DeserializeOwned>(&self, key: &str, ttl: Option<u64>) -> Option<T> {
        crate::storage::diagnostics::cache_result(self.get_inner(key, ttl))
    }
    fn get_inner<T: DeserializeOwned>(&self, key: &str, ttl: Option<u64>) -> Option<T> {
        perf::count(&perf::CACHE_READS, 1);
        let row: Option<(String, i64)> = self
            .cache
            .query_row(
                "SELECT value,updated FROM cache_v1 WHERE key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()?;
        let row = row.or_else(|| {
            let legacy = key
                .strip_prefix("project:modrinth:")
                .map(|s| format!("project:{s}"))
                .or_else(|| {
                    key.strip_prefix("versions:modrinth:")
                        .map(|s| format!("versions:{s}"))
                })?;
            self.cache
                .query_row(
                    "SELECT value,updated FROM cache_v1 WHERE key=?1",
                    [legacy],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()
                .ok()
                .flatten()
        });
        let (raw, time) = row?;
        if ttl.is_some_and(|seconds| now().saturating_sub(time.max(0) as u64) >= seconds) {
            return None;
        }
        serde_json::from_str(&raw)
            .inspect_err(|_| crate::storage::diagnostics::cache_failure())
            .ok()
    }
    pub fn put<T: Serialize>(&self, key: &str, value: &T) -> Result<(), String> {
        self.put_many(&[(key.to_owned(), value)])
    }
    pub fn info(&self, hash: &str) -> Option<FileOnlineInfo> {
        self.info_many(&[hash.into()]).ok()?.remove(hash)
    }
    pub fn binding(&self, hash: &str) -> Option<ProjectRef> {
        self.main
            .query_row(
                "SELECT value FROM app_metadata WHERE key=?1",
                [format!("online-binding:{hash}")],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(|v| decode_binding(&v))
    }
    pub fn platform_info(&self, hash: &str, platform: ModPlatform) -> Option<FileOnlineInfo> {
        let mut info = self
            .get::<FileOnlineInfo>(&format!("platform-file:{}:{hash}", platform.key()), None)
            .or_else(|| {
                self.get::<FileOnlineInfo>(&format!("file:{hash}"), None)
                    .filter(|i| i.platform == platform)
            });
        if let Some(i) = info.as_mut() {
            i.manual = false;
        }
        apply_binding(
            hash,
            &mut info,
            self.binding(hash).filter(|p| p.platform == platform),
        );
        info
    }
    pub fn put_info(&self, info: &FileOnlineInfo) -> Result<(), String> {
        self.archive_legacy(&info.sha256)?;
        self.put(
            &format!("platform-file:{}:{}", info.platform.key(), info.sha256),
            info,
        )?;
        self.select_info(&info.sha256)
    }
    fn archive_legacy(&self, hash: &str) -> Result<(), String> {
        if let Some(info) = self.get::<FileOnlineInfo>(&format!("file:{hash}"), None) {
            let key = format!("platform-file:{}:{hash}", info.platform.key());
            if self.get::<FileOnlineInfo>(&key, None).is_none() {
                self.put(&key, &info)?;
            }
        }
        Ok(())
    }
    fn select_info(&self, hash: &str) -> Result<(), String> {
        let selected = if let Some(binding) = self.binding(hash) {
            self.platform_info(hash, binding.platform)
        } else {
            let mr = self.platform_info(hash, ModPlatform::Modrinth);
            let cf = self.platform_info(hash, ModPlatform::Curseforge);
            mr.as_ref()
                .filter(|i| i.exact.is_some())
                .cloned()
                .or_else(|| cf.filter(|i| i.exact.is_some()))
                .or(mr)
        };
        if let Some(info) = selected {
            self.put(&format!("file:{hash}"), &info)?;
        }
        Ok(())
    }
    pub fn bind(&self, hash: &str, project: Option<&ProjectRef>) -> Result<(), String> {
        if self.binding(hash).as_ref() == project {
            return Ok(());
        }
        self.archive_legacy(hash)?;
        // 首次写入平台化关联前备份主库；旧字符串关联保持兼容读取。
        let marker = self
            .main
            .query_row(
                "SELECT value FROM app_metadata WHERE key='platform-bindings-v2'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if marker.is_none() {
            let path = std::path::Path::new(
                self.main
                    .path()
                    .ok_or(ui_text!("errors.libraryPathUnavailable"))?,
            )
            .parent()
            .ok_or(ui_text!("errors.libraryFolderUnavailable"))?
            .join("schema-backups");
            std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            let _guard =
                crate::storage::platform::directory_guard(&path).map_err(|e| e.to_string())?;
            let mut destination = Connection::open(
                path.join(format!("platform-bindings-{}.db", uuid::Uuid::new_v4())),
            )
            .map_err(|e| e.to_string())?;
            let backup = rusqlite::backup::Backup::new(&self.main, &mut destination)
                .map_err(|e| e.to_string())?;
            backup
                .run_to_completion(128, Duration::from_millis(10), None)
                .map_err(|e| e.to_string())?;
        }
        let tx = self
            .main
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        if let Some(project) = project {
            let value = serde_json::to_string(project).map_err(|e| e.to_string())?;
            tx.execute("INSERT INTO app_metadata(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![format!("online-binding:{hash}"),value]).map_err(|e|e.to_string())?;
        } else {
            tx.execute(
                "DELETE FROM app_metadata WHERE key=?1",
                [format!("online-binding:{hash}")],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO app_metadata(key,value) VALUES('platform-bindings-v2','1')",
            [],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO app_metadata(key,value) VALUES('online-binding-revision','1') ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+1",[]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.select_info(hash)
    }
    pub fn revision(&self) -> String {
        let a: i64 = self
            .cache
            .query_row("SELECT value FROM revision_v1 WHERE id=1", [], |r| r.get(0))
            .unwrap_or(0);
        let b: String = self
            .main
            .query_row(
                "SELECT value FROM app_metadata WHERE key='online-binding-revision'",
                [],
                |r| r.get(0),
            )
            .unwrap_or_default();
        format!("{a}:{b}")
    }
}

use super::mod_information::StoredInformation;
// 检查时间和派生展示不改变平台事实，不应使文件计划无故失效。
fn semantic_record(raw: &str) -> serde_json::Value {
    let mut value: serde_json::Value = serde_json::from_str(raw).unwrap_or(serde_json::Value::Null);
    if let Some(record) = value.as_object_mut() {
        record.remove("updatedAt");
        record.remove("display");
    }
    value
}
impl OnlineStore {
    pub(super) fn information(
        &self,
        hash: &str,
        declarations: &[ModDeclaration],
    ) -> Result<StoredInformation, String> {
        self.information_many(&[(hash, declarations)])?
            .remove(hash)
            .ok_or(ui_text!("errors.noValidInformationGenerated").into())
    }
    pub(super) fn force_information(
        &self,
        hash: &str,
        declarations: &[ModDeclaration],
    ) -> Result<(), String> {
        self.put(&format!("declarations-v1:{hash}"), &declarations)?;
        self.cache
            .execute(
                "DELETE FROM cache_v1 WHERE key=?1 OR key=?2",
                params![
                    format!("information-v1:{hash}"),
                    format!("information-v2:{hash}")
                ],
            )
            .map_err(|e| e.to_string())?;
        self.information(hash, declarations).map(|_| ())
    }
    pub(super) fn information_many(
        &self,
        files: &[(&str, &[ModDeclaration])],
    ) -> Result<std::collections::BTreeMap<String, StoredInformation>, String> {
        let hashes: Vec<_> = files.iter().map(|(hash, _)| hash.to_string()).collect();
        let information = self.info_many(&hashes)?;
        let records = self.stored_information(&hashes)?;
        self.resolve_information(
            files
                .iter()
                .map(|&(hash, declarations)| (hash, Some(declarations))),
            &information,
            records,
        )
    }
    pub(super) fn stored_information(
        &self,
        hashes: &[String],
    ) -> Result<BTreeMap<String, StoredInformation>, String> {
        self.get_many(
            &hashes
                .iter()
                .flat_map(|h| [format!("information-v2:{h}"), format!("information-v1:{h}")])
                .collect::<Vec<_>>(),
        )
    }
    pub(super) fn resolve_information<'a>(
        &self,
        files: impl Iterator<Item = (&'a str, Option<&'a [ModDeclaration]>)> + Clone,
        information: &BTreeMap<String, FileOnlineInfo>,
        mut records: BTreeMap<String, StoredInformation>,
    ) -> Result<BTreeMap<String, StoredInformation>, String> {
        let content = self.get_many::<u64>(
            &files
                .clone()
                .map(|(hash, _)| format!("content:{hash}"))
                .collect::<Vec<_>>(),
        )?;
        let mut result = BTreeMap::new();
        let mut updated = vec![];
        for (hash, declarations) in files {
            if result.contains_key(hash) {
                continue;
            }
            let info = information.get(hash);
            let binding = info
                .filter(|i| i.manual)
                .and_then(|i| i.project_ref())
                .map(|p| format!("{}:{}", p.platform.key(), p.project_id))
                .unwrap_or_default();
            let fingerprint = format!(
                "platform-v3:{hash}:{}:{binding}",
                content
                    .get(&format!("content:{hash}"))
                    .map(u64::to_string)
                    .unwrap_or_default()
            );
            let old = records
                .remove(&format!("information-v2:{hash}"))
                .or_else(|| records.remove(&format!("information-v1:{hash}")));
            let record = match old {
                Some(record) if record.fingerprint == fingerprint => record,
                old => {
                    let Some(declarations) =
                        declarations.or_else(|| old.as_ref().map(|v| v.declarations.as_slice()))
                    else {
                        continue;
                    };
                    perf::count(&perf::INFORMATION_BUILDS, 1);
                    let top = declarations
                        .iter()
                        .filter(|m| m.nested_path.is_none())
                        .cloned()
                        .collect::<Vec<_>>();
                    let mut record = super::mod_information::compose_information(&top, info);
                    record.fingerprint = fingerprint;
                    updated.push((format!("information-v2:{hash}"), record.clone()));
                    record
                }
            };
            result.insert(hash.to_string(), record);
        }
        self.put_many(&updated)?;
        Ok(result)
    }
}

fn apply_binding(hash: &str, info: &mut Option<FileOnlineInfo>, project: Option<ProjectRef>) {
    if let Some(project) = project {
        let record = info.get_or_insert(FileOnlineInfo {
            platform: Default::default(),
            sha256: hash.into(),
            project_id: None,
            project: None,
            display: None,
            manual: true,
            exact: None,
            updated_at: 0,
        });
        if record.platform != project.platform {
            record.exact = None;
            record.project = None;
        }
        record.platform = project.platform;
        if record
            .exact
            .as_ref()
            .is_some_and(|v| v.project_id != project.project_id || v.platform != project.platform)
        {
            record.exact = None;
        }
        record.project_id = Some(project.project_id);
        if record
            .project
            .as_ref()
            .is_some_and(|p| Some(&p.id) != record.project_id.as_ref())
        {
            record.project = None;
        }
        record.manual = true;
    }
}

fn decode_binding(value: &str) -> ProjectRef {
    serde_json::from_str(value).unwrap_or_else(|_| ProjectRef {
        platform: ModPlatform::Modrinth,
        project_id: value.into(),
    })
}
