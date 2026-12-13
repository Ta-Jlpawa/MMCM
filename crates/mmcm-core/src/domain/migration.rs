use super::UiMessage;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MigrationRoot {
    Instance,
    GameRoot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum MigrationMode {
    Copy,
    Move,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MigrationItem {
    pub id: String,
    pub category: String,
    pub name: String,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MigrationDiscovery {
    pub id: String,
    pub directory: String,
    pub items: Vec<MigrationItem>,
    pub notices: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MigrationRequest {
    pub discovery_id: String,
    pub target_id: String,
    pub target_root: MigrationRoot,
    pub mode: MigrationMode,
    pub item_ids: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MigrationEstimate {
    pub bytes: String,
    pub files: u32,
    pub skipped: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MigrationPreview {
    pub id: String,
    pub source: String,
    pub target: String,
    pub conflicts: Vec<String>,
    pub skipped: Vec<String>,
    pub items: Vec<String>,
    pub bytes: String,
    pub files: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "camelCase")]
pub struct MigrationProgress {
    #[serde(default)]
    #[ts(optional)]
    pub ui: Option<UiMessage>,
    pub active: bool,
    pub phase: String,
    pub bytes: String,
    pub total_bytes: String,
    pub completed: u32,
    pub total: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MigrationOutcome {
    pub success: bool,
    pub message: String,
    pub skipped: Vec<String>,
    pub residuals: Vec<String>,
    #[serde(default)]
    pub scope: super::ChangeScope,
}
