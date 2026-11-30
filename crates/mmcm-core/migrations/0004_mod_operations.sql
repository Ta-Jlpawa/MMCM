ALTER TABLE instances ADD COLUMN read_only INTEGER NOT NULL DEFAULT 1;
CREATE TABLE file_operations (
    id TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    record TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE file_operation_roots (
    operation_id TEXT NOT NULL REFERENCES file_operations(id),
    root_identity TEXT NOT NULL,
    PRIMARY KEY(operation_id, root_identity)
);
CREATE INDEX file_operations_state ON file_operations(state);
