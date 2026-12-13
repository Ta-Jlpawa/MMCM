//! 可丢弃的文件元数据索引，按实际路径和文件属性增量更新。
use crate::domain::ModDeclaration;
use crate::storage::diagnostics as perf;
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) type Metadata = (String, Vec<ModDeclaration>, Vec<String>);
pub(super) struct FileIndex {
    connection: Connection,
    pending: HashMap<PathBuf, (String, Metadata)>,
}

pub(super) fn stamp(path: &Path) -> std::io::Result<String> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::other(ui_text!(
            "errors.modPathIsNotARegularFile"
        )));
    }
    stamp_metadata(&metadata)
}
pub(super) fn stamp_metadata(metadata: &fs::Metadata) -> std::io::Result<String> {
    Ok(format!(
        "{}:{:?}:{:?}",
        metadata.len(),
        metadata.modified()?,
        metadata.created().ok()
    ))
}

impl FileIndex {
    pub fn initialize(root: &Path) -> Option<()> {
        let connection = Connection::open(root.join("file-index.sqlite3")).ok()?;
        connection.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS metadata_v2(path TEXT PRIMARY KEY, stamp TEXT NOT NULL, payload TEXT NOT NULL); CREATE TABLE IF NOT EXISTS icons_v1(hash TEXT PRIMARY KEY, png BLOB);").ok()?;
        Some(())
    }
    pub fn open(root: &Path) -> Option<Self> {
        let value = Self::open_inner(root);
        if value.is_none() {
            crate::storage::diagnostics::cache_failure();
        }
        value
    }
    fn open_inner(root: &Path) -> Option<Self> {
        perf::count(&perf::INDEX_CONNECTIONS, 1);
        if !root.join("file-index.sqlite3").exists() {
            Self::initialize(root)?;
        }
        let connection = Connection::open(root.join("file-index.sqlite3")).ok()?;
        connection
            .busy_timeout(std::time::Duration::from_secs(2))
            .ok()?;
        Some(Self {
            connection,
            pending: HashMap::new(),
        })
    }
    pub fn get(&self, path: &Path, stamp: &str) -> Option<Metadata> {
        crate::storage::diagnostics::cache_result(self.get_inner(path, stamp))
    }
    fn get_inner(&self, path: &Path, stamp: &str) -> Option<Metadata> {
        if let Some((saved, value)) = self.pending.get(path)
            && saved == stamp
        {
            return Some(value.clone());
        }
        let raw: Option<String> = self
            .connection
            .prepare_cached("SELECT payload FROM metadata_v2 WHERE path=?1 AND stamp=?2")
            .ok()?
            .query_row(params![path.to_string_lossy(), stamp], |row| row.get(0))
            .optional()
            .ok()?;
        serde_json::from_str(&raw?)
            .inspect_err(|_| crate::storage::diagnostics::cache_failure())
            .ok()
    }
    pub fn icon(&self, hash: &str) -> Option<Option<Vec<u8>>> {
        self.connection
            .query_row("SELECT png FROM icons_v1 WHERE hash=?1", [hash], |row| {
                row.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }
    pub fn put_icon(&self, hash: &str, png: Option<&[u8]>) {
        let _ = self.connection.execute(
            "INSERT OR REPLACE INTO icons_v1(hash,png) VALUES(?1,?2)",
            params![hash, png],
        );
    }
    pub fn put(&mut self, path: &Path, stamp: String, value: Metadata) {
        self.pending.insert(path.to_owned(), (stamp, value));
    }
    pub fn forget(&mut self, paths: &[PathBuf]) {
        let Ok(transaction) = self.connection.transaction() else {
            return;
        };
        for path in paths {
            self.pending.remove(path);
            if transaction
                .execute(
                    "DELETE FROM metadata_v2 WHERE path=?1",
                    params![path.to_string_lossy()],
                )
                .is_err()
            {
                return;
            }
        }
        let _ = transaction.commit();
    }
}
impl Drop for FileIndex {
    fn drop(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        // 索引损坏或写入失败不影响主目录与文件事务，下次按文件重建。
        let Ok(transaction) = self.connection.transaction() else {
            return;
        };
        for (path, (stamp, value)) in &self.pending {
            let Ok(payload) = serde_json::to_string(value) else {
                continue;
            };
            if transaction.execute("INSERT INTO metadata_v2(path,stamp,payload) VALUES(?1,?2,?3) ON CONFLICT(path) DO UPDATE SET stamp=excluded.stamp,payload=excluded.payload",params![path.to_string_lossy(),stamp,payload]).is_err() { return; }
        }
        let _ = transaction.commit();
    }
}
