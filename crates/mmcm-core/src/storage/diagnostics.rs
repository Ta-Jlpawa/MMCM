//! 按需读取的进程内计数，不启动后台监控，也不记录用户文件内容。
use std::sync::atomic::{AtomicU64, Ordering};
static MEMORY_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
static CACHE_FAILURES: AtomicU64 = AtomicU64::new(0);
pub(crate) static ONLINE_CONNECTIONS: AtomicU64 = AtomicU64::new(0);
pub(crate) static INDEX_CONNECTIONS: AtomicU64 = AtomicU64::new(0);
pub(crate) static CACHE_READS: AtomicU64 = AtomicU64::new(0);
pub(crate) static INFORMATION_BUILDS: AtomicU64 = AtomicU64::new(0);
pub(crate) static INVENTORIES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HASH_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static API_REQUESTS: AtomicU64 = AtomicU64::new(0);
pub(crate) static API_RETRIES: AtomicU64 = AtomicU64::new(0);
pub(crate) static CDN_REQUESTS: AtomicU64 = AtomicU64::new(0);
pub(crate) static CDN_RETRIES: AtomicU64 = AtomicU64::new(0);
pub(crate) static SHARED_WAITERS: AtomicU64 = AtomicU64::new(0);
pub(crate) static FULL_SNAPSHOTS: AtomicU64 = AtomicU64::new(0);
pub(crate) static PROGRESS_SNAPSHOTS: AtomicU64 = AtomicU64::new(0);
static MIGRATION_READERS: AtomicU64 = AtomicU64::new(0);
static MIGRATION_PEAK_READERS: AtomicU64 = AtomicU64::new(0);
pub(crate) fn count(counter: &AtomicU64, n: u64) {
    counter.fetch_add(n, Ordering::Relaxed);
}
#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkDiagnostics {
    pub online_connections: u64,
    pub index_connections: u64,
    pub cache_read_statements: u64,
    pub information_builds: u64,
    pub inventory_enumerations: u64,
    pub mod_hash_bytes: u64,
    pub api_requests: u64,
    pub api_retries: u64,
    pub cdn_requests: u64,
    pub cdn_retries: u64,
    pub shared_waiters: u64,
    pub full_snapshots: u64,
    pub progress_snapshots: u64,
    pub migration_readers: u64,
    pub migration_peak_readers: u64,
}
pub fn work_diagnostics() -> WorkDiagnostics {
    let read = |c: &AtomicU64| c.load(Ordering::Relaxed);
    WorkDiagnostics {
        online_connections: read(&ONLINE_CONNECTIONS),
        index_connections: read(&INDEX_CONNECTIONS),
        cache_read_statements: read(&CACHE_READS),
        information_builds: read(&INFORMATION_BUILDS),
        inventory_enumerations: read(&INVENTORIES),
        mod_hash_bytes: read(&HASH_BYTES),
        api_requests: read(&API_REQUESTS),
        api_retries: read(&API_RETRIES),
        cdn_requests: read(&CDN_REQUESTS),
        cdn_retries: read(&CDN_RETRIES),
        shared_waiters: read(&SHARED_WAITERS),
        full_snapshots: read(&FULL_SNAPSHOTS),
        progress_snapshots: read(&PROGRESS_SNAPSHOTS),
        migration_readers: read(&MIGRATION_READERS),
        migration_peak_readers: read(&MIGRATION_PEAK_READERS),
    }
}
#[derive(Default)]
pub(crate) struct MigrationReaders(u64);
impl MigrationReaders {
    pub fn opened(&mut self) {
        self.0 += 1;
        let active = MIGRATION_READERS.fetch_add(1, Ordering::Relaxed) + 1;
        MIGRATION_PEAK_READERS.fetch_max(active, Ordering::Relaxed);
    }
}
impl Drop for MigrationReaders {
    fn drop(&mut self) {
        MIGRATION_READERS.fetch_sub(self.0, Ordering::Relaxed);
    }
}
#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheCapacity {
    pub online_bytes: u64,
    pub index_bytes: u64,
    pub online_records: u64,
    pub icons: u64,
}
pub fn cache_capacity(root: &std::path::Path) -> CacheCapacity {
    let bytes = |name: &str| std::fs::metadata(root.join(name)).map_or(0, |m| m.len());
    let rows = |name: &str, sql: &str| {
        rusqlite::Connection::open_with_flags(
            root.join(name),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()
        .and_then(|c| c.query_row(sql, [], |r| r.get::<_, i64>(0)).ok())
        .map(|n| n.max(0) as u64)
        .unwrap_or(0)
    };
    CacheCapacity {
        online_bytes: bytes("online-cache.sqlite3") + bytes("online-cache.sqlite3-wal"),
        index_bytes: bytes("file-index.sqlite3") + bytes("file-index.sqlite3-wal"),
        online_records: rows("online-cache.sqlite3", "SELECT count(*) FROM cache_v1"),
        icons: rows("file-index.sqlite3", "SELECT count(*) FROM icons_v1"),
    }
}
#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheDiagnostics {
    pub memory_hits: u64,
    pub persistent_hits: u64,
    pub misses: u64,
    pub failures: u64,
}
pub(crate) fn memory_hit() {
    MEMORY_HITS.fetch_add(1, Ordering::Relaxed);
}
pub(crate) fn cache_failure() {
    CACHE_FAILURES.fetch_add(1, Ordering::Relaxed);
}
pub(crate) fn cache_result<T>(value: Option<T>) -> Option<T> {
    if value.is_some() {
        CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    }
    value
}
pub fn cache_diagnostics() -> CacheDiagnostics {
    CacheDiagnostics {
        memory_hits: MEMORY_HITS.load(Ordering::Relaxed),
        persistent_hits: CACHE_HITS.load(Ordering::Relaxed),
        misses: CACHE_MISSES.load(Ordering::Relaxed),
        failures: CACHE_FAILURES.load(Ordering::Relaxed),
    }
}
