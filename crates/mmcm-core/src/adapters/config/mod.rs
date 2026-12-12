mod json;
pub mod form;
mod toml;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

use sha2::{Digest, Sha256};

use crate::domain::{
    ConfigDifference, ConfigDifferenceKind, ConfigEdit, ConfigEntry, ConfigFormat,
    ConfigInspection, ConfigKeyChange, ConfigPatchPreview, ConfigReadOnlyReason, ConfigValueKind,
};

pub const MAX_CONFIG_BYTES: usize = 5 * 1024 * 1024;
const MAX_DEPTH: usize = 128;
const MAX_EDITS: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("配置仅支持只读查看：{0:?}")]
    ReadOnly(ConfigReadOnlyReason),
    #[error("配置键不存在")]
    MissingKey,
    #[error("同一配置键不能重复修改")]
    DuplicateEdit,
    #[error("当前只支持已有的字符串、布尔值、整数和有限浮点数")]
    UnsupportedValue,
    #[error("配置值类型不一致")]
    TypeMismatch,
    #[error("替换内容必须是当前格式的单个有效标量字面量")]
    InvalidReplacement,
    #[error("候选配置未通过保真校验")]
    IntegrityCheck,
    #[error("配置内容或修改数量超过当前预算")]
    ResourceLimit,
}

impl ConfigError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::ReadOnly(_) => "CONFIG_READ_ONLY",
            Self::MissingKey => "CONFIG_KEY_MISSING",
            Self::DuplicateEdit => "CONFIG_DUPLICATE_EDIT",
            Self::UnsupportedValue => "CONFIG_VALUE_UNSUPPORTED",
            Self::TypeMismatch => "CONFIG_TYPE_MISMATCH",
            Self::InvalidReplacement => "CONFIG_REPLACEMENT_INVALID",
            Self::IntegrityCheck => "CONFIG_INTEGRITY_FAILED",
            Self::ResourceLimit => "CONFIG_RESOURCE_LIMIT",
        }
    }
}

struct LocatedEntry {
    entry: ConfigEntry,
    span: Range<usize>,
    semantic: String,
}

struct ParsedConfig {
    entries: Vec<LocatedEntry>,
}

pub fn fingerprint(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// 扩展名仅选择解析器，语法验证失败后降级，不能据此推断模组归属。
pub fn format_for_path(path: &std::path::Path) -> ConfigFormat {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if extension.eq_ignore_ascii_case("toml") => ConfigFormat::Toml,
        Some(extension) if extension.eq_ignore_ascii_case("json") => ConfigFormat::Json,
        _ => ConfigFormat::Text,
    }
}

fn source_text(bytes: &[u8]) -> Result<(&str, usize), ConfigReadOnlyReason> {
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(ConfigReadOnlyReason::ResourceLimit);
    }
    let offset = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        3
    } else {
        0
    };
    let text = std::str::from_utf8(&bytes[offset..])
        .map_err(|_| ConfigReadOnlyReason::UnsupportedEncoding)?;
    // UTF-16 的 ASCII 文本也可能通过 UTF-8 解码，不能将其当作普通文本。
    if text.contains('\0') {
        return Err(ConfigReadOnlyReason::UnsupportedEncoding);
    }
    Ok((text, offset))
}

fn parse(format: ConfigFormat, text: &str) -> Result<ParsedConfig, ConfigReadOnlyReason> {
    match format {
        ConfigFormat::Json => json::parse(text),
        ConfigFormat::Toml => toml::parse(text),
        ConfigFormat::Text => Err(ConfigReadOnlyReason::UnsupportedFormat),
    }
}

pub fn inspect(format: ConfigFormat, bytes: &[u8]) -> ConfigInspection {
    let mut inspection = ConfigInspection {
        format,
        source_sha256: fingerprint(bytes),
        text: None,
        entries: Vec::new(),
        read_only_reason: None,
    };
    match source_text(bytes) {
        Ok((text, _)) => {
            inspection.text = String::from_utf8(bytes.to_vec()).ok();
            match parse(format, text) {
                Ok(parsed) => {
                    inspection.entries = parsed.entries.into_iter().map(|item| item.entry).collect()
                }
                Err(reason) => inspection.read_only_reason = Some(reason),
            }
        }
        Err(reason) => inspection.read_only_reason = Some(reason),
    }
    inspection
}

// 仅在内存中修改选中值的字节区间，BOM、注释、换行与其他字节直接保留。
pub fn preview_patch(
    format: ConfigFormat,
    bytes: &[u8],
    edits: &[ConfigEdit],
) -> Result<ConfigPatchPreview, ConfigError> {
    if edits.len() > MAX_EDITS {
        return Err(ConfigError::ResourceLimit);
    }
    let (text, offset) = source_text(bytes).map_err(ConfigError::ReadOnly)?;
    let original = parse(format, text).map_err(ConfigError::ReadOnly)?;
    let original_index: HashMap<_, _> = original
        .entries
        .iter()
        .map(|entry| (&entry.entry.path, entry))
        .collect();
    let mut seen = HashSet::new();
    let mut replacements = Vec::new();
    let mut changes = Vec::new();
    let mut candidate_length = bytes.len();
    for edit in edits {
        if !seen.insert(&edit.path) {
            return Err(ConfigError::DuplicateEdit);
        }
        let current = original_index
            .get(&edit.path)
            .ok_or(ConfigError::MissingKey)?;
        if !current.entry.editable {
            return Err(ConfigError::UnsupportedValue);
        }
        if edit.replacement.len() > MAX_CONFIG_BYTES {
            return Err(ConfigError::ResourceLimit);
        }
        let replacement = match format {
            ConfigFormat::Json => json::literal(&edit.replacement)?,
            ConfigFormat::Toml => toml::literal(&edit.replacement)?,
            ConfigFormat::Text => {
                return Err(ConfigError::ReadOnly(
                    ConfigReadOnlyReason::UnsupportedFormat,
                ));
            }
        };
        if replacement.entry.value.kind != current.entry.value.kind {
            return Err(ConfigError::TypeMismatch);
        }
        if replacement.semantic == current.semantic {
            continue;
        }
        candidate_length = candidate_length - current.span.len() + edit.replacement.len();
        if candidate_length > MAX_CONFIG_BYTES {
            return Err(ConfigError::ResourceLimit);
        }
        changes.push(ConfigKeyChange {
            path: edit.path.clone(),
            before: current.entry.value.clone(),
            after: replacement.entry.value,
        });
        replacements.push((
            current.span.start + offset..current.span.end + offset,
            edit.replacement.as_str(),
        ));
    }
    replacements.sort_by_key(|(span, _)| span.start);
    let mut candidate = Vec::new();
    let mut cursor = 0;
    for (span, replacement) in replacements {
        if span.start < cursor
            || !text.is_char_boundary(span.start - offset)
            || !text.is_char_boundary(span.end - offset)
        {
            return Err(ConfigError::IntegrityCheck);
        }
        candidate.extend_from_slice(&bytes[cursor..span.start]);
        candidate.extend_from_slice(replacement.as_bytes());
        cursor = span.end;
    }
    candidate.extend_from_slice(&bytes[cursor..]);
    let (candidate_source, _) = source_text(&candidate).map_err(ConfigError::ReadOnly)?;
    let checked = parse(format, candidate_source).map_err(|_| ConfigError::IntegrityCheck)?;
    if checked.entries.len() != original.entries.len() {
        return Err(ConfigError::IntegrityCheck);
    }
    let checked_index: HashMap<_, _> = checked
        .entries
        .iter()
        .map(|entry| (&entry.entry.path, entry))
        .collect();
    let changed_index: HashMap<_, _> = changes
        .iter()
        .map(|change| (&change.path, change))
        .collect();
    for old in &original.entries {
        let new = checked_index
            .get(&old.entry.path)
            .ok_or(ConfigError::IntegrityCheck)?;
        let expected = changed_index.get(&old.entry.path);
        if let Some(change) = expected {
            if new.entry.value != change.after {
                return Err(ConfigError::IntegrityCheck);
            }
        } else if new.entry.value != old.entry.value {
            return Err(ConfigError::IntegrityCheck);
        }
    }
    Ok(ConfigPatchPreview {
        source_sha256: fingerprint(bytes),
        candidate_sha256: fingerprint(&candidate),
        candidate_text: String::from_utf8(candidate).map_err(|_| ConfigError::IntegrityCheck)?,
        changes,
    })
}

fn scalar_kind(kind: ConfigValueKind) -> bool {
    matches!(
        kind,
        ConfigValueKind::String
            | ConfigValueKind::Boolean
            | ConfigValueKind::Integer
            | ConfigValueKind::Float
    )
}

// 数组作为一个整体比较，元素顺序保持语义；格式变化本身不算值变化。
pub fn compare(
    format: ConfigFormat,
    before: &[u8],
    after: &[u8],
) -> Result<Vec<ConfigDifference>, ConfigError> {
    let (before, _) = source_text(before).map_err(ConfigError::ReadOnly)?;
    let (after, _) = source_text(after).map_err(ConfigError::ReadOnly)?;
    let before = parse(format, before).map_err(ConfigError::ReadOnly)?;
    let after = parse(format, after).map_err(ConfigError::ReadOnly)?;
    let mut entries = BTreeMap::new();
    for entry in &before.entries {
        entries.insert(&entry.entry.path, (Some(entry), None));
    }
    for entry in &after.entries {
        entries.entry(&entry.entry.path).or_insert((None, None)).1 = Some(entry);
    }
    let mut differences = Vec::new();
    for (path, (before, after)) in entries {
        let kind = match (before, after) {
            (None, Some(_)) => ConfigDifferenceKind::Added,
            (Some(_), None) => ConfigDifferenceKind::Removed,
            (Some(before), Some(after)) if before.entry.value.kind != after.entry.value.kind => {
                ConfigDifferenceKind::TypeChanged
            }
            (Some(before), Some(after)) if before.semantic != after.semantic => {
                ConfigDifferenceKind::ValueChanged
            }
            _ => continue,
        };
        differences.push(ConfigDifference {
            path: path.clone(),
            kind,
            before: before.map(|entry| entry.entry.value.clone()),
            after: after.map(|entry| entry.entry.value.clone()),
        });
    }
    Ok(differences)
}
