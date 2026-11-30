use super::OperationState;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ModAction {
    Import,
    Remove,
    Copy,
    Move,
    Enable,
    Disable,
    Replace,
    Restore,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModOperationRequest {
    pub action: ModAction,
    pub instance_id: String,
    pub artifact_id: Option<String>,
    pub target_instance_id: Option<String>,
    pub source_file: Option<String>,
    pub restore_operation_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ImpactLevel {
    Block,
    Unknown,
    Notice,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModImpact {
    pub code: String,
    pub level: ImpactLevel,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileStep {
    pub instance_id: String,
    pub instance_root: String,
    pub root_identity: String,
    pub relative_path: String,
    pub before_sha256: Option<String>,
    pub after_sha256: Option<String>,
    pub before_size: String,
    pub after_size: String,
    pub snapshot: Option<String>,
    pub applied: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModOperationPreview {
    pub id: String,
    pub action: ModAction,
    pub steps: Vec<FileStep>,
    pub affected_mod_ids: Vec<String>,
    pub impacts: Vec<ModImpact>,
    pub snapshot_bytes: String,
    pub no_change: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileOperationRecord {
    pub id: String,
    pub schema_version: u32,
    pub action: ModAction,
    pub state: OperationState,
    pub steps: Vec<FileStep>,
    pub parent_operation_id: Option<String>,
    pub restored_by: Option<String>,
    pub error_code: Option<String>,
    pub created_at_unix_ms: String,
    pub no_change: bool,
}
