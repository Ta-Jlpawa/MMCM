use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum LoaderKind {
    Vanilla,
    NeoForge,
    Fabric,
    Forge,
    Unknown,
}

impl LoaderKind {
    pub fn supports_mods(self) -> bool {
        matches!(self, Self::Fabric | Self::Forge | Self::NeoForge)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeSide {
    Client,
    Server,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstanceEnvironment {
    pub minecraft_version: Option<String>,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    pub side: RuntimeSide,
    pub manual: bool,
    pub evidence: Vec<String>,
}

impl Default for InstanceEnvironment {
    fn default() -> Self {
        Self {
            minecraft_version: None,
            loader: LoaderKind::Unknown,
            loader_version: None,
            side: RuntimeSide::Unknown,
            manual: false,
            evidence: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstanceRecord {
    pub id: String,
    pub name: String,
    pub game_directory: String,
    pub physical_identity: String,
    pub environment: InstanceEnvironment,
    pub shared_instance_ids: Vec<String>,
    pub scanned_at: Option<String>,
    pub artifact_count: u32,
    pub config_count: u32,
    pub warning_count: u32,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModDependency {
    pub id: String,
    pub constraint: String,
    pub kind: String,
    pub side: String,
}

// 身份使用加载器命名空间与声明 ID，嵌套位置不等同于独立安装文件。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModDeclaration {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub loader: LoaderKind,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub dependencies: Vec<ModDependency>,
    pub provides: Vec<String>,
    pub environment: String,
    pub metadata_entry: String,
    pub nested_path: Option<String>,
    pub content_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModArtifact {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub id: String,
    pub relative_path: String,
    pub sha256: Option<String>,
    pub size_bytes: String,
    pub source: String,
    pub mods: Vec<ModDeclaration>,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModSummary {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub id: String,
    pub relative_path: String,
    pub names: Vec<String>,
    pub mod_ids: Vec<String>,
    pub versions: Vec<String>,
    pub declaration_count: u32,
    pub nested_count: u32,
    pub issues: Vec<String>,
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConfigScope {
    Instance,
    DefaultTemplate,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSummary {
    pub id: String,
    pub relative_path: String,
    pub format: super::ConfigFormat,
    pub scope: ConfigScope,
    pub size_bytes: String,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub detected_environment: InstanceEnvironment,
    pub artifact_count: u32,
    pub declaration_count: u32,
    pub config_count: u32,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ScanState {
    Running,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScanTask {
    pub id: String,
    pub instance_id: String,
    pub state: ScanState,
    pub phase: String,
    pub processed: u32,
    pub total: u32,
    pub report: Option<ScanReport>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModPage {
    pub items: Vec<ModSummary>,
    pub total: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModListFilter {
    pub enabled: Option<bool>,
    pub warnings: Option<bool>,
    pub loader: Option<LoaderKind>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPage {
    pub items: Vec<ConfigSummary>,
    pub total: u32,
}
