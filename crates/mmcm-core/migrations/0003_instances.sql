CREATE TABLE instances (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    game_directory TEXT NOT NULL,
    physical_identity TEXT NOT NULL,
    environment TEXT NOT NULL,
    scanned_at TEXT,
    report TEXT
);
CREATE INDEX instances_physical ON instances(physical_identity);
CREATE TABLE scanned_mods (
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    search_text TEXT NOT NULL,
    summary TEXT NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY(instance_id, id)
);
CREATE TABLE scanned_configs (
    instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY(instance_id, id)
);
