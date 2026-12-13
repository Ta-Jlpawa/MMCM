//! 标准格式与纯路径规则；此模块不授予下载、解压或登记权限。
pub mod curseforge;
pub mod modrinth;
mod zip_directory;
use crate::domain::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufReader, Read, Seek},
    path::Path,
};
pub const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 200_000;
pub const MAX_FILE: u64 = 64 * 1024 * 1024 * 1024;
pub const MAX_EXPANDED: u64 = 256 * 1024 * 1024 * 1024;
// 归档本体包含压缩开销和中央目录，独立于单个展开文件预算。
pub const MAX_ARCHIVE: u64 = MAX_EXPANDED + 2 * 1024 * 1024 * 1024;
pub const MISSING_REPORT: &str = "MMCM-缺失模组清单.json";
pub type Result<T> = std::result::Result<T, CommandError>;
pub fn error(code: &str, message: impl Into<String>) -> CommandError {
    CommandError::new(code, message)
}
pub fn relative(value: &str) -> Result<String> {
    let value = value.replace('\\', "/");
    if value.is_empty()
        || value.len() > 2048
        || value.split('/').any(|s| {
            let stem = s
                .split('.')
                .next()
                .unwrap_or("")
                .trim_end_matches(' ')
                .to_uppercase();
            s.is_empty()
                || matches!(s, "." | "..")
                || s.ends_with(['.', ' '])
                || s.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c))
                || matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
                )
                || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                    && stem[3..].chars().count() == 1
                    && "123456789¹²³".contains(&stem[3..]))
        })
    {
        return Err(error(
            "packPath",
            ui_text!("errors.invalidOrOutOfBoundsModpackPath"),
        ));
    }
    crate::storage::game_paths::validate_relative(Path::new(&value))
        .map_err(|_| error("packPath", ui_text!("errors.invalidModpackPath")))?;
    Ok(value)
}
// 启动器私有文件沿用同一套根路径规则，既不导出，也不从覆盖层安装。
fn launcher_root(lower_root: &str) -> bool {
    lower_root.starts_with("launcher_")
        || lower_root.starts_with("hmcl")
        || lower_root.starts_with("pcl")
}
pub fn allowed_content(path: &str) -> bool {
    let lower = path.to_lowercase();
    let root = lower.split('/').next().unwrap_or("");
    !matches!(
        root,
        "versions"
            | "libraries"
            | "assets"
            | "runtime"
            | "runtimes"
            | "natives"
            | "logs"
            | "crash-reports"
            | "webcache"
            | "webview"
            | ".git"
            | ".minecraft"
            | "mmcm-缺失模组清单.json"
    ) && !root.starts_with(".mmcm")
        && !root.starts_with("mmcm-")
        && !launcher_root(root)
        && !matches!(
            root,
            "accounts.json"
                | "usercache.json"
                | "usernamecache.json"
                | "curseforge-key.dpapi"
                | "mmcm.db"
                | "online-cache.sqlite3"
                | "file-index.sqlite3"
        )
        && !lower.ends_with(".dpapi")
}
pub fn content_path(path: &str) -> Result<String> {
    let path = relative(path)?;
    if !allowed_content(&path) {
        return Err(error(
            "packReservedPath",
            format!(ui_text!("errors.protectedPathInModpack"), path = path),
        ));
    }
    Ok(path)
}
pub fn environment(mc: &str, loader: LoaderKind, version: &str) -> Result<EnvironmentSpec> {
    if !loader.supports_mods()
        || version.is_empty()
        || mc.is_empty()
        || mc.len() > 100
        || version.len() > 100
        || [mc, version].iter().any(|s| {
            !s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        })
    {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.missingExactSupportedMinecraftOrLoaderVersion"),
        ));
    }
    if mc.starts_with("1.")
        && mc
            .split('.')
            .nth(1)
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|n| n < 18)
    {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.onlyModernMinecraft118InstallationsAre"),
        ));
    }
    Ok(EnvironmentSpec {
        minecraft: mc.into(),
        loader,
        loader_version: version.into(),
    })
}
pub fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= 4096)
        .ok_or_else(|| {
            error(
                "invalidPack",
                format!(ui_text!("errors.missingOrInvalidModpackField"), key = key),
            )
        })
}
pub fn array<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    let a = v.get(key).and_then(Value::as_array).ok_or_else(|| {
        error(
            "invalidPack",
            format!(ui_text!("errors.modpackFieldMustBeAnArray"), key = key),
        )
    })?;
    if a.len() > MAX_ENTRIES {
        return Err(error(
            "packBudget",
            ui_text!("errors.tooManyModpackEntries"),
        ));
    }
    Ok(a)
}
pub fn metadata(v: &Value, format: PackFormat) -> Result<PackMetadata> {
    let optional = |key: &str| -> Result<String> {
        match v.get(key) {
            None => Ok(String::new()),
            Some(Value::String(s)) if s.len() <= 4096 => Ok(s.clone()),
            _ => Err(error(
                "invalidPack",
                format!(ui_text!("errors.fieldMustBeAStringUpTo"), key = key),
            )),
        }
    };
    Ok(PackMetadata {
        name: string(v, "name")?.into(),
        version: string(
            v,
            if format == PackFormat::Modrinth {
                "versionId"
            } else {
                "version"
            },
        )?
        .into(),
        author: optional("author")?,
        summary: optional("summary")?,
    })
}
pub fn valid_hash(v: &str, len: usize) -> bool {
    v.len() == len && v.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn parse<R: Read + Seek>(reader: R, sha256: String) -> Result<PackDefinition> {
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let entries = zip_directory::count(&mut reader)?;
    let mut zip = zip::ZipArchive::new(reader).map_err(|_| {
        error(
            "invalidPack",
            ui_text!("errors.cannotReadFileAsAZIPModpack"),
        )
    })?;
    if zip.len() != entries {
        return Err(error(
            "packCollision",
            ui_text!("errors.duplicateZIPDirectoryEntry"),
        ));
    }
    if zip.len() > MAX_ENTRIES {
        return Err(error(
            "packBudget",
            ui_text!("errors.tooManyArchiveEntries"),
        ));
    }
    let mut names = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let f = zip
            .by_index_data(i)
            .map_err(|_| error("invalidPack", ui_text!("errors.unreadableArchiveDirectory")))?;
        if f.encrypted() || !zip::SUPPORTED_COMPRESSION_METHODS.contains(&f.compression()) {
            return Err(error(
                "invalidPack",
                ui_text!("errors.encryptedOrUnsupportedCompression"),
            ));
        }
        let name = relative(
            f.name()
                .map_err(|_| error("packPath", ui_text!("errors.invalidArchiveNameEncoding")))?
                .trim_end_matches('/'),
        )?;
        let kind = f.unix_mode().unwrap_or(0) & 0o170000;
        if !matches!(kind, 0 | 0o100000 | 0o040000) {
            return Err(error(
                "packPath",
                ui_text!("errors.linksAndSpecialFilesAreUnsupported"),
            ));
        }
        if f.size() > MAX_FILE {
            return Err(error(
                "packBudget",
                format!(ui_text!("errors.fileExceedsLimit"), name = name),
            ));
        }
        total = total
            .checked_add(f.size())
            .ok_or_else(|| error("packBudget", ui_text!("errors.extractedSizeOverflow")))?;
        if total > MAX_EXPANDED {
            return Err(error(
                "packBudget",
                ui_text!("errors.totalExtractedSizeExceedsLimit"),
            ));
        }
        if names
            .insert(name.to_lowercase(), (name, i, f.is_dir(), f.size()))
            .is_some()
        {
            return Err(error(
                "packCollision",
                ui_text!("errors.duplicateOrCaseConflictingEntries"),
            ));
        }
    }
    let mr = names.get("modrinth.index.json");
    let cf = names.get("manifest.json");
    let (format, index) = match (mr, cf) {
        (Some(m), None) if m.0 == "modrinth.index.json" => (PackFormat::Modrinth, m.1),
        (None, Some(c)) if c.0 == "manifest.json" => (PackFormat::Curseforge, c.1),
        _ => {
            return Err(error(
                "invalidPack",
                ui_text!("errors.zipRootMustContainExactlyOneStandard"),
            ));
        }
    };
    let file = zip
        .by_index(index)
        .map_err(|_| error("invalidPack", ui_text!("errors.cannotReadRootManifest")))?;
    if file.size() > MAX_MANIFEST {
        return Err(error("packBudget", ui_text!("errors.manifestExceeds16MiB")));
    }
    let mut raw = Vec::new();
    file.take(MAX_MANIFEST + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_MANIFEST {
        return Err(error(
            "packBudget",
            ui_text!("errors.manifestExceedsSizeLimit"),
        ));
    }
    let manifest: Value = serde_json::from_slice(&raw)
        .map_err(|_| error("invalidPack", ui_text!("errors.rootManifestIsNotValidUTF8")))?;
    let (mut definition, overrides) = match format {
        PackFormat::Modrinth => (modrinth::parse(&manifest)?, "overrides".into()),
        PackFormat::Curseforge => curseforge::parse(&manifest)?,
    };
    definition.archive_sha256 = sha256;
    let mut targets = BTreeMap::new();
    for file in std::mem::take(&mut definition.files) {
        if !file.path.is_empty() {
            insert(&mut targets, file)?
        } else {
            definition.files.push(file)
        }
    }
    let overrides_prefix = format!("{overrides}/");
    let mut ignored_launcher_files = 0;
    for (_, (name, index, directory, size)) in names {
        if directory {
            continue;
        }
        let layer_path = if let Some(path) = name.strip_prefix(&overrides_prefix) {
            Some((1, path))
        } else if format == PackFormat::Modrinth {
            name.strip_prefix("client-overrides/").map(|p| (2, p))
        } else {
            None
        };
        if let Some((layer, path)) = layer_path {
            // 整个归档名称已经过 relative 校验；这里只排除随包附带的启动器数据。
            let root = path.split('/').next().unwrap_or_default();
            if launcher_root(&root.to_ascii_lowercase()) {
                ignored_launcher_files += 1;
                continue;
            }
            let path = content_path(path)?;
            let is_mod = path.starts_with("mods/")
                && (path.ends_with(".jar") || path.ends_with(".jar.disabled"));
            insert(
                &mut targets,
                PackFile {
                    id: format!("embedded:{index}"),
                    path,
                    source: PackFileSource::Embedded {
                        entry_index: index as u32,
                    },
                    size: Some(size),
                    required: true,
                    is_mod,
                    layer,
                },
            )?;
        }
    }
    if ignored_launcher_files > 0 {
        definition.warnings.push(format!(
            ui_text!("errors.skippedLauncherSpecificFiles"),
            ignored_launcher_files = ignored_launcher_files
        ));
    }
    let mut final_files: Vec<_> = targets.into_values().collect();
    final_files.append(&mut definition.files);
    check_paths(
        final_files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| !p.is_empty()),
    )?;
    let total = final_files
        .iter()
        .try_fold(0u64, |n, f| n.checked_add(f.size.unwrap_or(0)))
        .ok_or_else(|| error("packBudget", ui_text!("errors.finalFileSizeOverflow")))?;
    if total > MAX_EXPANDED {
        return Err(error(
            "packBudget",
            ui_text!("errors.finalTotalSizeExceedsLimit"),
        ));
    }
    definition.files = final_files;
    Ok(definition)
}
fn insert(targets: &mut BTreeMap<String, PackFile>, file: PackFile) -> Result<()> {
    let key = file.path.to_lowercase();
    if let Some(old) = targets.get(&key) {
        if old.layer == file.layer || old.path != file.path {
            return Err(error(
                "packCollision",
                format!(ui_text!("errors.ambiguousTargetPath"), path = file.path),
            ));
        }
        if old.layer > file.layer {
            return Ok(());
        }
    }
    targets.insert(key, file);
    Ok(())
}
pub fn check_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Result<()> {
    let mut files = BTreeSet::new();
    let mut spellings = BTreeMap::new();
    for p in paths {
        let path = relative(p)?;
        for (end, _) in path.match_indices('/') {
            let prefix = &path[..end];
            if spellings
                .insert(prefix.to_lowercase(), prefix.to_owned())
                .is_some_and(|old| old != prefix)
            {
                return Err(error(
                    "packCollision",
                    ui_text!("errors.targetFolderCaseConflict"),
                ));
            }
        }
        let lower = path.to_lowercase();
        if !files.insert(lower) {
            return Err(error(
                "packCollision",
                ui_text!("errors.duplicateTargetPath"),
            ));
        }
    }
    for p in &files {
        for (index, _) in p.match_indices('/') {
            if files.contains(&p[..index]) {
                return Err(error(
                    "packCollision",
                    ui_text!("errors.targetFileAndDirectoryConflict"),
                ));
            }
        }
    }
    Ok(())
}
pub fn manifest(pack: &PackDefinition) -> Result<(String, Value)> {
    for value in [&pack.metadata.name, &pack.metadata.version] {
        if value.trim().is_empty() || value.len() > 4096 {
            return Err(error(
                "invalidPack",
                ui_text!("errors.packNameAndVersionAreEmptyOr"),
            ));
        }
    }
    if pack.files.len() > MAX_ENTRIES {
        return Err(error("packBudget", ui_text!("errors.tooManyFiles")));
    }
    check_paths(
        pack.files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| !p.is_empty()),
    )?;
    let total = pack
        .files
        .iter()
        .try_fold(0u64, |n, f| n.checked_add(f.size.unwrap_or(0)))
        .ok_or_else(|| error("packBudget", ui_text!("errors.totalSizeOverflow")))?;
    if total > MAX_EXPANDED
        || pack
            .files
            .iter()
            .any(|f| f.size.is_some_and(|n| n > MAX_FILE))
    {
        return Err(error("packBudget", ui_text!("errors.fileExceedsSizeLimit")));
    }
    let result: (String, Value) = match pack.format {
        PackFormat::Modrinth => ("modrinth.index.json".into(), modrinth::write(pack)?),
        PackFormat::Curseforge => ("manifest.json".into(), curseforge::write(pack)?),
    };
    match pack.format {
        PackFormat::Modrinth => {
            modrinth::parse(&result.1)?;
        }
        PackFormat::Curseforge => {
            curseforge::parse(&result.1)?;
        }
    }
    Ok(result)
}
