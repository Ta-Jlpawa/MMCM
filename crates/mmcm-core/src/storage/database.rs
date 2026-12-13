use std::{fs, path::Path, time::Duration};

use rusqlite::Connection;

use crate::CoreError;

pub const DATABASE_VERSION: u32 = 4;

// 新数据库用事务初始化；高版本数据库保持原样并拒绝打开。
pub fn initialize_database(path: &Path) -> Result<u32, CoreError> {
    let parent = path.parent().ok_or(CoreError::InvalidExecutablePath)?;
    let _lease = super::platform::data_mutex(parent)?;
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(3))?;
    let version: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > DATABASE_VERSION {
        return Err(CoreError::UnsupportedSchema {
            found: version,
            supported: DATABASE_VERSION,
        });
    }
    if version > 0 && version < DATABASE_VERSION {
        let backup_root = parent.join("schema-backups");
        fs::create_dir_all(&backup_root)?;
        let _backup_guard = super::platform::directory_guard(&backup_root)?;
        let backup_path =
            backup_root.join(format!("mmcm-schema-{version}-{}.db", uuid::Uuid::new_v4()));
        let mut destination = Connection::open(&backup_path)?;
        {
            let backup = rusqlite::backup::Backup::new(&connection, &mut destination)?;
            if !matches!(backup.step(-1)?, rusqlite::backup::StepResult::Done) {
                return Err(CoreError::Database(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                    Some(ui_text!("errors.databaseBackupIncomplete").to_owned()),
                )));
            }
        }
        drop(destination);
        fs::OpenOptions::new()
            .write(true)
            .open(backup_path)?
            .sync_all()?;
    }
    if version < DATABASE_VERSION {
        let transaction = connection.transaction()?;
        if version == 0 {
            transaction.execute_batch(include_str!("../../migrations/0001_initial.sql"))?;
        }
        if version < 2 {
            transaction
                .execute_batch(include_str!("../../migrations/0002_file_transactions.sql"))?;
        }
        if version < 3 {
            transaction.execute_batch(include_str!("../../migrations/0003_instances.sql"))?;
        }
        if version < 4 {
            transaction.execute_batch(include_str!("../../migrations/0004_mod_operations.sql"))?;
        }
        transaction.pragma_update(None, "user_version", DATABASE_VERSION)?;
        transaction.commit()?;
    }
    connection.query_row(
        "SELECT value FROM app_metadata WHERE key = 'product'",
        [],
        |row| row.get::<_, String>(0),
    )?;
    Ok(DATABASE_VERSION)
}

pub fn pending_operation_count(path: &Path) -> Result<u32, CoreError> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(3))?;
    Ok(connection.query_row("SELECT (SELECT COUNT(*) FROM operations WHERE state IN ('planned','prepared','applying','recoveryRequired')) + (SELECT COUNT(*) FROM file_operations WHERE state IN ('planned','prepared','applying','recoveryRequired'))", [], |row| row.get(0))?)
}
