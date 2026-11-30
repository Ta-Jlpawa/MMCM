use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConfigFormat {
    Toml,
    Json,
    Text,
}

// 数值始终以原文字面量传输，前端不能转换为 Number。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConfigValueKind {
    String,
    Boolean,
    Integer,
    Float,
    Null,
    Array,
    Object,
    Datetime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigValue {
    pub kind: ConfigValueKind,
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntry {
    pub path: Vec<String>,
    pub value: ConfigValue,
    pub editable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConfigReadOnlyReason {
    UnsupportedFormat,
    UnsupportedEncoding,
    InvalidSyntax,
    DuplicateKey,
    UnsupportedStructure,
    ResourceLimit,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigInspection {
    pub format: ConfigFormat,
    pub source_sha256: String,
    pub text: Option<String>,
    pub entries: Vec<ConfigEntry>,
    pub read_only_reason: Option<ConfigReadOnlyReason>,
}

// replacement 是目标格式的单个字面量；键路径使用分段数组消除点号歧义。
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEdit {
    pub path: Vec<String>,
    pub replacement: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigKeyChange {
    pub path: Vec<String>,
    pub before: ConfigValue,
    pub after: ConfigValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConfigDifferenceKind {
    Added,
    Removed,
    ValueChanged,
    TypeChanged,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigDifference {
    pub path: Vec<String>,
    pub kind: ConfigDifferenceKind,
    pub before: Option<ConfigValue>,
    pub after: Option<ConfigValue>,
}

// 仅生成候选文本，不包含文件系统写入权限或实例管理授权。
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigPatchPreview {
    pub source_sha256: String,
    pub candidate_sha256: String,
    pub candidate_text: String,
    pub changes: Vec<ConfigKeyChange>,
}
