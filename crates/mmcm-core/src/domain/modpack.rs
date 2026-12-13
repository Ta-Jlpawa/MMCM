use super::UiMessage;
use super::{ChangeScope, CommandError, FileRef, LoaderKind};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PackFormat {
    Modrinth,
    Curseforge,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PackModMode {
    Embedded,
    References,
    #[default]
    PreferReferences,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvironmentSpec {
    pub minecraft: String,
    pub loader: LoaderKind,
    pub loader_version: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackMetadata {
    pub name: String,
    pub version: String,
    pub author: String,
    pub summary: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct PackHashes {
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub sha512: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PackFileSource {
    Embedded {
        entry_index: u32,
    },
    Public {
        urls: Vec<String>,
        hashes: PackHashes,
    },
    Platform {
        reference: FileRef,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackFile {
    pub id: String,
    pub path: String,
    pub source: PackFileSource,
    #[ts(type = "number | null")]
    pub size: Option<u64>,
    pub required: bool,
    pub is_mod: bool,
    pub layer: u8,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackDefinition {
    pub format: PackFormat,
    pub metadata: PackMetadata,
    pub environment: EnvironmentSpec,
    pub archive_sha256: String,
    pub files: Vec<PackFile>,
    pub warnings: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackEntry {
    pub id: String,
    pub path: String,
    pub category: String,
    pub directory: bool,
    pub selected: bool,
    #[ts(type = "number")]
    pub bytes: u64,
    pub required: bool,
    pub enabled: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackEntryPage {
    pub entries: Vec<PackEntry>,
    pub total: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PackInspectRequest {
    Import { selection: String },
    Instance { instance_id: String },
    Group { group_id: String },
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackInspection {
    pub id: String,
    pub revision: u32,
    pub importing: bool,
    pub format: PackFormat,
    pub metadata: PackMetadata,
    pub environment: EnvironmentSpec,
    pub source_directory: Option<String>,
    pub shared_directory: bool,
    pub selected: u32,
    #[ts(type = "number")]
    pub bytes: u64,
    pub warnings: Vec<String>,
    pub blockers: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PackExecuteOptions {
    Import {
        root_id: String,
        directory_id: String,
        name: String,
        optional_ids: Vec<String>,
        java_selection: Option<String>,
        #[serde(default)]
        settings: PackImportSettings,
    },
    Export {
        output_selection: String,
        format: PackFormat,
        metadata: PackMetadata,
        environment: EnvironmentSpec,
        mode: PackModMode,
        selected_ids: Vec<String>,
        overwrite: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
pub struct PackImportSettings {
    pub auto_install_minecraft: bool,
    pub auto_install_loader: bool,
    pub auto_download_java: bool,
    pub download_concurrency: u8,
    pub segmented_downloads: bool,
}
impl Default for PackImportSettings {
    fn default() -> Self {
        Self {
            auto_install_minecraft: true,
            auto_install_loader: true,
            auto_download_java: false,
            download_concurrency: 12,
            segmented_downloads: true,
        }
    }
}
impl PackImportSettings {
    pub(crate) fn workers(self) -> usize {
        usize::from(self.download_concurrency.clamp(1, 32))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PackState {
    Inspecting,
    Ready,
    Installing,
    Acquiring,
    AwaitingDecision,
    Committing,
    Packing,
    Verifying,
    Completed,
    Failed,
    Cancelling,
    Cancelled,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MissingPackMod {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub reference: Option<FileRef>,
    pub path: String,
    pub hashes: PackHashes,
    pub required: bool,
    pub reason_code: String,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct JavaDownloadOffer {
    pub major: u32,
    pub release: String,
    pub source: String,
    pub destination: String,
    #[ts(type = "number")]
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PackQuestion {
    Export {
        warnings: Vec<String>,
        files: u32,
        #[ts(type = "number")]
        bytes: u64,
        output: String,
        overwrite: bool,
    },
    Java {
        offer: JavaDownloadOffer,
    },
    Environment {
        issue: CommandError,
        repairable: bool,
    },
    Files {
        missing: Vec<MissingPackMod>,
        errors: Vec<CommandError>,
        replaceable_ids: Vec<String>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PackDecision {
    Export,
    Retry,
    SkipEnvironment,
    RepairEnvironment,
    DownloadJava,
    SkipJava,
    UseJava {
        selection: String,
    },
    Files {
        skip_ids: Vec<String>,
        replacements: std::collections::BTreeMap<String, String>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackOutcome {
    pub instance_id: Option<String>,
    pub output: Option<String>,
    pub java_path: Option<String>,
    pub skipped_mods: Vec<MissingPackMod>,
    pub warnings: Vec<String>,
    pub residuals: Vec<String>,
    pub scope: ChangeScope,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackProgress {
    #[serde(default)]
    #[ts(optional)]
    pub ui: Option<UiMessage>,
    pub id: String,
    pub revision: u32,
    pub state: PackState,
    pub phase: String,
    pub current_file: Option<String>,
    #[ts(type = "number")]
    pub done_bytes: u64,
    #[ts(type = "number | null")]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub download: Option<PackDownloadProgress>,
    pub completed_files: u32,
    pub total_files: u32,
    pub question: Option<PackQuestion>,
    pub error: Option<CommandError>,
    pub outcome: Option<PackOutcome>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackDownloadProgress {
    pub active_files: Vec<String>,
    #[ts(type = "number")]
    pub done_bytes: u64,
    #[ts(type = "number | null")]
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum PackPicker {
    Import,
    Output,
    Java,
    Replacement,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PackSelection {
    pub handle: String,
    pub path: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackEstimate {
    pub files: u32,
    #[ts(type = "number")]
    pub bytes: u64,
}
