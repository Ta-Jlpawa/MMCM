//! 整合包纯计划：准确引用、导出方式与最终覆盖关系，不执行网络或文件操作。
use crate::{
    adapters::modpack::{self, Result, error},
    domain::*,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub struct ExportFile {
    pub id: String,
    pub path: String,
    pub hashes: PackHashes,
    pub bytes: u64,
    pub enabled: bool,
    pub is_mod: bool,
    /// None 表示没有平台证据，不等于已经获准重新分发。
    pub redistribution: Option<bool>,
    pub references: Vec<ExactReference>,
}

#[derive(Debug, Clone)]
pub struct ExactReference {
    pub source: PackFileSource,
    pub hashes: PackHashes,
    pub bytes: u64,
}

pub fn export_plan(
    format: PackFormat,
    metadata: PackMetadata,
    environment: EnvironmentSpec,
    mode: PackModMode,
    sources: &[ExportFile],
) -> Result<PackDefinition> {
    modpack::environment(
        &environment.minecraft,
        environment.loader,
        &environment.loader_version,
    )?;
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    let mut embedded = 0;
    let mut ids = BTreeSet::new();
    for file in sources {
        if !ids.insert(&file.id) {
            return Err(error(
                "packCollision",
                ui_text!("errors.duplicateExportEntry"),
            ));
        }
        let path = modpack::content_path(&file.path)?;
        if file.bytes > modpack::MAX_FILE
            || !file
                .hashes
                .sha256
                .as_deref()
                .is_some_and(|h| modpack::valid_hash(h, 64))
        {
            return Err(error(
                "integrity",
                ui_text!("errors.missingExportSourceSnapshot"),
            ));
        }
        let reference = if mode == PackModMode::Embedded
            || !file.is_mod
            || !file.enabled
            || path.ends_with(".disabled")
        {
            None
        } else {
            file.references
                .iter()
                .find(|reference| usable_reference(format, reference, file))
        };
        let source = if let Some(reference) = reference {
            reference.source.clone()
        } else {
            if file.is_mod && mode == PackModMode::References {
                return Err(error(
                    "packReference",
                    format!(
                        ui_text!("errors.cannotCreateAnExactEnabledReferenceFor"),
                        path = path
                    ),
                ));
            }
            if file.redistribution == Some(false) {
                return Err(error(
                    "distributionRestricted",
                    format!(
                        ui_text!("errors.platformDistributionPolicyProhibitsEmbedding"),
                        path = path
                    ),
                ));
            }
            if file.is_mod && file.redistribution.is_none() {
                embedded += 1;
            }
            PackFileSource::Embedded {
                entry_index: files.len() as u32,
            }
        };
        files.push(PackFile {
            id: file.id.clone(),
            path,
            source,
            size: Some(file.bytes),
            required: true,
            is_mod: file.is_mod,
            layer: 0,
        });
    }
    if embedded > 0 {
        warnings.push(format!(
            ui_text!("backend.embeddedModsNotice"),
            count = embedded
        ));
    }
    let pack = PackDefinition {
        format,
        metadata,
        environment,
        archive_sha256: String::new(),
        files,
        warnings,
    };
    modpack::manifest(&pack)?;
    Ok(pack)
}

pub(super) fn usable_reference(
    format: PackFormat,
    reference: &ExactReference,
    file: &ExportFile,
) -> bool {
    if reference.bytes != file.bytes {
        return false;
    }
    let hash_valid = reference
        .hashes
        .sha1
        .as_deref()
        .is_some_and(|h| modpack::valid_hash(h, 40))
        || reference
            .hashes
            .sha512
            .as_deref()
            .is_some_and(|h| modpack::valid_hash(h, 128));
    if !hash_valid || !super::files::matches(&file.hashes, &reference.hashes) {
        return false;
    }
    match (&reference.source, format) {
        (PackFileSource::Public { urls, hashes }, PackFormat::Modrinth) => {
            hashes
                .sha1
                .as_deref()
                .is_some_and(|h| modpack::valid_hash(h, 40))
                && hashes
                    .sha512
                    .as_deref()
                    .is_some_and(|h| modpack::valid_hash(h, 128))
                && super::files::matches(&file.hashes, hashes)
                && !urls.is_empty()
                && urls.len() <= 16
                && urls.iter().all(|u| {
                    reqwest::Url::parse(u).is_ok_and(|url| {
                        super::http::validate_url(&url, super::http::DownloadKind::Pack).is_ok()
                    })
                })
        }
        (PackFileSource::Platform { reference }, PackFormat::Curseforge) => {
            reference.platform == ModPlatform::Curseforge
                && [reference.project_id.as_str(), reference.file_id.as_str()]
                    .iter()
                    .all(|s| s.parse::<u32>().is_ok_and(|n| n > 0))
        }
        _ => false,
    }
}

/// CF 固定引用解析出真实文件名后调用，在下载之前消除已被覆盖的条目。
pub fn finalize_paths(files: Vec<PackFile>) -> Result<Vec<PackFile>> {
    let mut targets: BTreeMap<String, PackFile> = BTreeMap::new();
    for mut file in files {
        file.path = modpack::content_path(&file.path)?;
        let key = file.path.to_lowercase();
        if let Some(previous) = targets.get(&key) {
            if previous.path != file.path || previous.layer == file.layer {
                return Err(error(
                    "packCollision",
                    format!(ui_text!("errors.ambiguousTarget"), path = file.path),
                ));
            }
            if previous.layer > file.layer {
                continue;
            }
        }
        targets.insert(key, file);
    }
    let files: Vec<_> = targets.into_values().collect();
    modpack::check_paths(files.iter().map(|f| f.path.as_str()))?;
    let size = files
        .iter()
        .try_fold(0u64, |sum, f| sum.checked_add(f.size.unwrap_or(0)))
        .ok_or_else(|| error("packBudget", ui_text!("errors.finalSizeOverflow")))?;
    if files.len() > modpack::MAX_ENTRIES
        || size > modpack::MAX_EXPANDED
        || files
            .iter()
            .any(|f| f.size.is_some_and(|n| n > modpack::MAX_FILE))
    {
        return Err(error(
            "packBudget",
            ui_text!("errors.finalContentExceedsModpackLimit"),
        ));
    }
    Ok(files)
}

pub(super) fn can_skip_mod_download(code: &str) -> bool {
    matches!(
        code,
        "unavailable"
            | "fileNotFound"
            | "notFound"
            | "downloadRestricted"
            | "accessCondition"
            | "forbidden"
            | "missingApiKey"
            | "invalidApiKey"
            | "credentialUnreadable"
            | "network"
            | "download"
            | "downloadInterrupted"
            | "rateLimited"
            | "retryLater"
            | "integrity"
            | "sourcesUnavailable"
            | "sourceDisabled"
    )
}

pub fn missing_report(
    pack: &PackDefinition,
    missing: &[MissingPackMod],
    completed_at: &str,
) -> Result<Option<Value>> {
    if missing.is_empty() {
        return Ok(None);
    }
    let mut seen = BTreeSet::new();
    for item in missing {
        if !seen.insert(&item.id)
            || !pack
                .files
                .iter()
                .any(|f| f.id == item.id && f.is_mod && f.path == item.path)
        {
            return Err(error(
                "invalidDecision",
                ui_text!("errors.onlyConfirmedSkipsCanBeListedAs"),
            ));
        }
        if !can_skip_mod_download(&item.reason_code) {
            return Err(error(
                "invalidDecision",
                ui_text!("errors.thisErrorCannotBeSkipped"),
            ));
        }
    }
    Ok(Some(
        json!({"formatVersion":1,"pack":pack.metadata,"sourceSha256":pack.archive_sha256,"environment":pack.environment,"completedAt":completed_at,"missingMods":missing}),
    ))
}
