use super::UiMessage;
use super::{InstanceEnvironment, LoaderKind, ModDeclaration};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFile {
    pub id: String,
    pub name: String,
    pub sha256: String,
    pub mods: Vec<ModDeclaration>,
    pub issues: Vec<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GroupEntry {
    pub file_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModGroup {
    pub id: String,
    pub name: String,
    pub note: String,
    #[serde(default = "undeclared_loader")]
    pub loader: LoaderKind,
    #[serde(default)]
    pub minecraft_version: Option<String>,
    pub entries: Vec<GroupEntry>,
}

fn undeclared_loader() -> LoaderKind {
    LoaderKind::Unknown
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ManagedInstance {
    pub id: String,
    pub name: String,
    pub directory: String,
    pub mods_directory: String,
    pub environment: InstanceEnvironment,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ManagedGameRoot {
    pub id: String,
    pub directory: String,
    pub isolated: bool,
    pub instance_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LibraryCatalog {
    pub revision: u32,
    pub library_root: Option<String>,
    pub files: Vec<LibraryFile>,
    pub groups: Vec<ModGroup>,
    pub instances: Vec<ManagedInstance>,
    pub tags: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub game_roots: Vec<ManagedGameRoot>,
    #[serde(default)]
    pub recent_appends: std::collections::BTreeMap<String, AppendRecord>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstanceDirectorySnapshot {
    pub revision: u32,
    pub instances: Vec<ManagedInstance>,
    #[serde(default)]
    pub game_roots: Vec<ManagedGameRoot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstanceFile {
    pub path: String,
    pub name: String,
    pub sha256: String,
    pub enabled: bool,
    pub mods: Vec<ModDeclaration>,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstanceFileState {
    pub path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum LibraryIntent {
    Import {
        paths: Vec<String>,
        instance_id: Option<String>,
    },
    DeleteFiles {
        ids: Vec<String>,
    },
    ReplaceFile {
        id: String,
        path: String,
    },
    SaveGroup {
        group: ModGroup,
    },
    DeleteGroup {
        id: String,
    },
    CopyGroup {
        id: String,
        name: String,
    },
    Repair {
        old_id: String,
        new_id: String,
        group_id: Option<String>,
    },
    Tags {
        mod_id: String,
        tags: Vec<String>,
    },
    SaveInstance {
        instance: ManagedInstance,
        import_mods: bool,
    },
    RemoveInstance {
        id: String,
    },
    DeleteInstance {
        id: String,
        directory: String,
    },
    AddGameRoot {
        path: String,
        isolated: bool,
    },
    ScanGameRoot {
        id: String,
    },
    RemoveGameRoot {
        id: String,
    },
    LibraryRoot {
        path: String,
    },
    Apply {
        instance_id: String,
        group_id: Option<String>,
        file_ids: Vec<String>,
        mode: super::ApplyMode,
    },
    SetInstanceStates {
        instance_id: String,
        files: Vec<InstanceFileState>,
    },
    InstanceAction {
        instance_id: String,
        paths: Vec<String>,
        action: super::InstanceActionKind,
        target_id: Option<String>,
        group_name: Option<String>,
        #[serde(default)]
        group_environment: Option<InstanceEnvironment>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPreview {
    #[serde(default)]
    pub messages: std::collections::BTreeMap<String, UiMessage>,
    pub id: String,
    pub changes: Vec<String>,
    pub notices: Vec<String>,
    pub excluded: Vec<String>,
    pub blockers: Vec<String>,
    pub compatibility: Vec<String>,
    pub skipped_items: Vec<super::OperationNotice>,
    pub conflicts: Vec<super::OperationNotice>,
    pub requires_confirmation: bool,
    pub no_change: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LibraryOutcome {
    #[serde(default)]
    #[ts(optional)]
    pub ui: Option<UiMessage>,
    pub success: bool,
    pub message: String,
    pub residual_directory: Option<String>,
    #[serde(default)]
    pub scope: super::ChangeScope,
}

/// 每个目标实例仅保留最后一次成功追加；当前只记录变化，不保存备份文件。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AppendRecord {
    #[serde(default)]
    pub messages: std::collections::BTreeMap<String, UiMessage>,
    pub id: String,
    #[ts(type = "number")]
    pub completed_at: u64,
    pub kind: String,
    pub changes: Vec<AppendChange>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub migration: Option<MigrationSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MigrationSummary {
    pub mode: String,
    pub source: String,
    pub target: String,
    pub items: Vec<String>,
    pub replaced: Vec<String>,
    pub skipped: Vec<String>,
    pub bytes: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AppendChange {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
}
