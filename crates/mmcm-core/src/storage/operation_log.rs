use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    application::transactions::{FileChangePlan, TransactionError},
    domain::{ConfigFormat, OperationRecord, OperationState},
};

pub(crate) struct StoredOperation {
    pub(crate) record: OperationRecord,
    pub(crate) root_identity: String,
    pub(crate) format: ConfigFormat,
    pub(crate) staging_file_name: Option<String>,
}

pub(crate) struct OperationLog {
    connection: Connection,
}

fn tag<T: Serialize>(value: T) -> Result<String, TransactionError> {
    serde_json::to_value(value)?
        .as_str()
        .map(str::to_owned)
        .ok_or(TransactionError::InvalidJournal)
}

fn untag<T: DeserializeOwned>(value: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(value)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

pub(crate) fn now_ms() -> Result<i64, TransactionError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| TransactionError::InvalidJournal)?
        .as_millis()
        .try_into()
        .map_err(|_| TransactionError::InvalidJournal)
}

const SELECT: &str = "SELECT o.id, o.kind, o.parent_operation_id, o.state, f.instance_root, f.relative_path, f.source_sha256, f.candidate_sha256, f.snapshot_relative_path, o.created_at_unix_ms, o.error_code, f.root_identity, f.format, f.staging_file_name FROM operations o JOIN operation_files f ON f.operation_id = o.id";

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredOperation> {
    Ok(StoredOperation {
        record: OperationRecord {
            id: row.get(0)?,
            kind: untag(row.get(1)?)?,
            parent_operation_id: row.get(2)?,
            state: untag(row.get(3)?)?,
            instance_root: row.get(4)?,
            relative_path: row.get(5)?,
            source_sha256: row.get(6)?,
            candidate_sha256: row.get(7)?,
            snapshot_relative_path: row.get(8)?,
            created_at_unix_ms: row.get::<_, i64>(9)?.to_string(),
            error_code: row.get(10)?,
        },
        root_identity: row.get(11)?,
        format: untag(row.get(12)?)?,
        staging_file_name: row.get(13)?,
    })
}

impl OperationLog {
    pub(crate) fn open(path: &Path) -> Result<Self, TransactionError> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(3))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self { connection })
    }

    pub(crate) fn insert(
        &mut self,
        id: &str,
        plan: &FileChangePlan,
    ) -> Result<(), TransactionError> {
        let transaction = self.connection.transaction()?;
        let now = now_ms()?;
        transaction.execute("INSERT INTO operations(id, kind, parent_operation_id, state, created_at_unix_ms, updated_at_unix_ms) VALUES (?1, ?2, ?3, 'planned', ?4, ?4)", params![id, tag(plan.kind)?, plan.parent_operation_id, now])?;
        transaction.execute("INSERT INTO operation_files(operation_id, instance_root, root_identity, relative_path, format, source_sha256, candidate_sha256, source_size, candidate_size, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'planned')", params![id, plan.root.root.to_str().ok_or(TransactionError::InvalidRoot)?, plan.root.identity, plan.relative_path.to_str().ok_or(TransactionError::InvalidRelativePath)?, tag(plan.format)?, plan.preview.source_sha256, plan.preview.candidate_sha256, plan.source.len() as i64, plan.preview.candidate_text.len() as i64])?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn prepare(
        &mut self,
        id: &str,
        snapshot: &str,
        staging: &str,
    ) -> Result<(), TransactionError> {
        let transaction = self.connection.transaction()?;
        transaction.execute("UPDATE operation_files SET snapshot_relative_path=?2, staging_file_name=?3, state='prepared' WHERE operation_id=?1", params![id, snapshot, staging])?;
        transaction.execute(
            "UPDATE operations SET state='prepared', updated_at_unix_ms=?2 WHERE id=?1",
            params![id, now_ms()?],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn state(
        &mut self,
        id: &str,
        state: OperationState,
        error: Option<&str>,
    ) -> Result<(), TransactionError> {
        let transaction = self.connection.transaction()?;
        let state = tag(state)?;
        transaction.execute(
            "UPDATE operation_files SET state=?2 WHERE operation_id=?1",
            params![id, state],
        )?;
        transaction.execute(
            "UPDATE operations SET state=?2, error_code=?3, updated_at_unix_ms=?4 WHERE id=?1",
            params![id, state, error, now_ms()?],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn get(&self, id: &str) -> Result<StoredOperation, TransactionError> {
        self.connection
            .query_row(&format!("{SELECT} WHERE o.id=?1"), [id], row)
            .optional()?
            .ok_or(TransactionError::OperationMissing)
    }

    pub(crate) fn complete(
        &mut self,
        id: &str,
        recovered_parent: Option<&str>,
    ) -> Result<(), TransactionError> {
        let transaction = self.connection.transaction()?;
        let now = now_ms()?;
        transaction.execute(
            "UPDATE operation_files SET state='completed' WHERE operation_id=?1",
            [id],
        )?;
        transaction.execute("UPDATE operations SET state='completed', error_code=NULL, updated_at_unix_ms=?2 WHERE id=?1", params![id, now])?;
        if let Some(parent) = recovered_parent {
            transaction.execute("UPDATE operation_files SET state='cancelled' WHERE operation_id=?1 AND state IN ('planned','prepared','applying','recoveryRequired')", [parent])?;
            transaction.execute("UPDATE operations SET state='cancelled', error_code='RECOVERED', updated_at_unix_ms=?2 WHERE id=?1 AND state IN ('planned','prepared','applying','recoveryRequired')", params![parent, now])?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn pending(&self) -> Result<Vec<StoredOperation>, TransactionError> {
        let mut statement = self.connection.prepare(&format!("{SELECT} WHERE o.state IN ('planned','prepared','applying','recoveryRequired') ORDER BY o.created_at_unix_ms DESC, o.rowid DESC"))?;
        Ok(statement
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(crate) fn recent(&self, limit: u32) -> Result<Vec<OperationRecord>, TransactionError> {
        let mut statement = self.connection.prepare(&format!(
            "{SELECT} ORDER BY o.created_at_unix_ms DESC, o.rowid DESC LIMIT ?1"
        ))?;
        Ok(statement
            .query_map([limit.min(100)], |entry| Ok(row(entry)?.record))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
