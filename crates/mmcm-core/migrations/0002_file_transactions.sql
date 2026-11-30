-- 单文件操作日志；原始字节放在快照目录，数据库仅保存索引与指纹。
CREATE TABLE operations (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('apply', 'restore')),
    parent_operation_id TEXT REFERENCES operations(id),
    state TEXT NOT NULL CHECK (state IN ('planned', 'prepared', 'applying', 'completed', 'cancelled', 'failed', 'recoveryRequired')),
    created_at_unix_ms INTEGER NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL,
    error_code TEXT
);

CREATE TABLE operation_files (
    operation_id TEXT PRIMARY KEY NOT NULL REFERENCES operations(id),
    instance_root TEXT NOT NULL,
    root_identity TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    format TEXT NOT NULL CHECK (format IN ('toml', 'json', 'text')),
    source_sha256 TEXT NOT NULL,
    candidate_sha256 TEXT NOT NULL,
    source_size INTEGER NOT NULL,
    candidate_size INTEGER NOT NULL,
    snapshot_relative_path TEXT,
    staging_file_name TEXT,
    state TEXT NOT NULL CHECK (state IN ('planned', 'prepared', 'applying', 'completed', 'cancelled', 'failed', 'recoveryRequired'))
);

CREATE INDEX operations_state_time ON operations(state, created_at_unix_ms);
