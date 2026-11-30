use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum OperationState {
    Planned,
    Prepared,
    Applying,
    Completed,
    Cancelled,
    Failed,
    RecoveryRequired,
}

impl OperationState {
    pub fn is_pending(self) -> bool {
        matches!(
            self,
            Self::Planned | Self::Prepared | Self::Applying | Self::RecoveryRequired
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum OperationKind {
    Apply,
    Restore,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OperationRecord {
    pub id: String,
    pub kind: OperationKind,
    pub parent_operation_id: Option<String>,
    pub state: OperationState,
    pub instance_root: String,
    pub relative_path: String,
    pub source_sha256: String,
    pub candidate_sha256: String,
    pub snapshot_relative_path: Option<String>,
    pub created_at_unix_ms: String,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum CommitDisposition {
    Completed,
    NoChange,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CommitOutcome {
    pub disposition: CommitDisposition,
    pub operation: Option<OperationRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum RecoveryStatus {
    OriginalPresent,
    Applied,
    ExternalChange,
    Missing,
    Unavailable,
    RootChanged,
    Busy,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryInspection {
    pub operation: OperationRecord,
    pub status: RecoveryStatus,
    pub snapshot_valid: bool,
}
