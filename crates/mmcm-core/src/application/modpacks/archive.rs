//! 流式归档读写、只读来源快照与同卷发布。失败不会覆盖已存在的输出包。
use super::{environment::check_space, files};
use crate::{
    adapters::modpack::{self, Result, error},
    domain::*,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Debug, Clone)]
pub struct ExportSource {
    pub path: PathBuf,
    pub hashes: PackHashes,
    pub bytes: u64,
}

#[derive(Clone)]
pub(super) struct ImportArchive {
    pub(super) path: PathBuf,
    proof: SourceProof,
}
#[derive(Clone)]
enum SourceProof {
    Stamp(files::FileStamp),
    Digest(String),
}
impl ImportArchive {
    pub(super) fn inspect(path: PathBuf) -> Result<(Self, PackDefinition)> {
        let mut file = files::open(&path)?;
        let pack = modpack::parse(&mut file, String::new())?;
        // 预览结束即释放文件；无法可靠识别变化的文件系统按完整摘要绑定。
        let proof = match files::FileStamp::read(&file) {
            Ok(stamp) if stamp.changed.is_some() => SourceProof::Stamp(stamp),
            _ => SourceProof::Digest(files::archive_sha256(
                &mut file,
                &AtomicBool::new(false),
                |_, _| {},
            )?),
        };
        Ok((Self { path, proof }, pack))
    }
    pub(super) fn verify(
        &self,
        cancel: &AtomicBool,
        progress: impl FnMut(u64, u64),
    ) -> Result<(fs::File, String)> {
        let mut file = files::open(&self.path)?;
        let changed = || {
            error(
                "sourceChanged",
                ui_text!("errors.modpackSourceChangedSelectAgain"),
            )
        };
        if let SourceProof::Stamp(expected) = &self.proof
            && &files::FileStamp::read(&file)? != expected
        {
            return Err(changed());
        }
        let hash = files::archive_sha256(&mut file, cancel, progress)?;
        if let SourceProof::Digest(expected) = &self.proof
            && expected != &hash
        {
            return Err(changed());
        }
        Ok((file, hash))
    }
}
#[derive(Debug, Clone)]
pub struct DirectorySnapshot {
    pub root: PathBuf,
    pub files: Vec<String>,
    pub directories: Vec<String>,
    prefix: Option<String>,
}

impl DirectorySnapshot {
    /// 仅对已选目录枚举，目录集合用于发现压缩过程中新增、移除或替换的条目。
    pub fn capture(root: &Path, cancel: &AtomicBool) -> Result<Self> {
        Self::scan(root, None, cancel, true)
    }
    pub fn selected(root: &Path, prefix: &str, cancel: &AtomicBool) -> Result<Self> {
        Self::scan(root, Some(prefix), cancel, true)
    }
    // 导出检查紧接着会使用受保护的句柄读取每个文件，枚举时不重复打开。
    pub(super) fn enumerate(root: &Path, prefix: &str, cancel: &AtomicBool) -> Result<Self> {
        Self::scan(root, Some(prefix), cancel, false)
    }
    fn scan(
        root: &Path,
        prefix: Option<&str>,
        cancel: &AtomicBool,
        check_files: bool,
    ) -> Result<Self> {
        let mut files = Vec::new();
        let mut directories = Vec::new();
        Self::walk(root, prefix, cancel, |name, path, metadata| {
            if metadata.is_dir() {
                directories.push(name);
            } else {
                if check_files {
                    files::open(path)?;
                }
                files.push(name);
            }
            Ok(())
        })?;
        files.sort();
        directories.sort();
        Ok(Self {
            root: fs::canonicalize(root)?,
            files,
            directories,
            prefix: prefix.map(str::to_owned),
        })
    }

    // 预览只汇总目录枚举给出的大小，正式快照仍逐文件检查可读性和文件身份。
    pub(super) fn estimate(root: &Path, prefix: &str, cancel: &AtomicBool) -> Result<PackEstimate> {
        let mut result = PackEstimate::default();
        Self::walk(root, Some(prefix), cancel, |_, _, metadata| {
            if !metadata.is_dir() {
                result.files += 1;
                result.bytes = result
                    .bytes
                    .checked_add(metadata.len())
                    .ok_or_else(|| error("packBudget", ui_text!("errors.selectionSizeOverflow")))?;
            }
            Ok(())
        })?;
        Ok(result)
    }

    fn walk(
        root: &Path,
        prefix: Option<&str>,
        cancel: &AtomicBool,
        mut visit: impl FnMut(String, &Path, &fs::Metadata) -> Result<()>,
    ) -> Result<()> {
        let mut count = 0;
        let mut pending = vec![root.to_owned()];
        while let Some(path) = pending.pop() {
            files::cancelled(cancel)?;
            let _guard = crate::storage::platform::directory_guard(&path)?;
            for entry in fs::read_dir(&path)? {
                files::cancelled(cancel)?;
                let entry = entry?;
                let metadata = entry.metadata()?;
                let name = entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|_| error("packPath", ui_text!("errors.sourceFolderOutOfBounds")))?
                    .to_string_lossy()
                    .replace('\\', "/");
                if prefix.is_some_and(|p| !super::export::selectable(&format!("{p}/{name}"))) {
                    continue;
                }
                modpack::relative(&name)?;
                if metadata.file_type().is_symlink() {
                    return Err(error(
                        "packPath",
                        ui_text!("errors.cannotExportSymbolicLinks"),
                    ));
                }
                count += 1;
                if count > modpack::MAX_ENTRIES {
                    return Err(error("packBudget", ui_text!("errors.tooManySourceEntries")));
                }
                let child = entry.path();
                if metadata.is_dir() {
                    pending.push(child.clone());
                }
                visit(name, &child, &metadata)?;
            }
        }
        Ok(())
    }
    pub fn verify(&self, cancel: &AtomicBool) -> Result<()> {
        let actual = Self::scan(&self.root, self.prefix.as_deref(), cancel, true)?;
        if actual.files != self.files || actual.directories != self.directories {
            return Err(error(
                "sourceChanged",
                ui_text!("errors.sourceContentsChangedDuringExport"),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct OutputSnapshot {
    pub path: PathBuf,
    pub previous: Option<PackHashes>,
    pub identity: Option<String>,
}
impl OutputSnapshot {
    pub fn capture(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        let parent = path
            .parent()
            .ok_or_else(|| error("packPath", ui_text!("errors.invalidOutputFolder")))?;
        let _guard = crate::storage::platform::directory_guard(parent)?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| error("packPath", ui_text!("errors.invalidOutputFileName")))?;
        super::environment::component(name)?;
        let path = fs::canonicalize(parent)?.join(name);
        if path.exists() {
            let file = files::open(&path)?;
            let identity = crate::storage::platform::identity(&file)?;
            let (h, _) =
                files::digest_limit(&mut &file, modpack::MAX_ARCHIVE, cancel, &mut |_, _| {})?;
            Ok(Self {
                path,
                previous: Some(h),
                identity: Some(identity),
            })
        } else {
            Ok(Self {
                path,
                previous: None,
                identity: None,
            })
        }
    }
    fn verify(&self, cancel: &AtomicBool) -> Result<()> {
        let actual = Self::capture(&self.path, cancel)?;
        if actual.identity != self.identity
            || match (&actual.previous, &self.previous) {
                (Some(a), Some(e)) => !files::matches(a, e),
                (None, None) => false,
                _ => true,
            }
        {
            return Err(error(
                "outputChanged",
                ui_text!("errors.outputChangedConfirmReplacementAgain"),
            ));
        }
        Ok(())
    }
}

pub fn export(
    pack: &PackDefinition,
    sources: &BTreeMap<String, ExportSource>,
    trees: &[DirectorySnapshot],
    output: &OutputSnapshot,
    overwrite: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<()> {
    let (manifest_name, manifest) = modpack::manifest(pack)?;
    if output.previous.is_some() && !overwrite {
        return Err(error(
            "overwriteRequired",
            ui_text!("errors.outputExistsConfirmReplacement"),
        ));
    }
    for tree in trees {
        if output.path.starts_with(&tree.root) {
            return Err(error(
                "packPath",
                ui_text!("errors.outputCannotBeInsideExportSource"),
            ));
        }
    }
    for source in sources.values() {
        if fs::canonicalize(&source.path)? == output.path {
            return Err(error(
                "packPath",
                ui_text!("errors.outputCannotOverwriteExportSource"),
            ));
        }
    }
    let parent = output
        .path
        .parent()
        .ok_or_else(|| error("packPath", ui_text!("errors.invalidOutputFolder")))?;
    let _parent_guard = crate::storage::platform::directory_guard(parent)?;
    output.verify(cancel)?;
    let total = pack
        .files
        .iter()
        .filter(|f| matches!(f.source, PackFileSource::Embedded { .. }))
        .try_fold(0u64, |n, f| n.checked_add(f.size.unwrap_or(0)))
        .ok_or_else(|| error("packBudget", ui_text!("errors.exportSizeOverflow")))?;
    let reserve = output.path.metadata().map(|m| m.len()).unwrap_or(0);
    check_space(
        parent,
        total
            .saturating_add(reserve)
            .saturating_add(16 * 1024 * 1024),
    )?;
    let stage = tempfile::Builder::new()
        .prefix(".mmcm-pack-export-")
        .tempdir_in(parent)?;
    let archive = stage.path().join("pack.zip");
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&archive)?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer
        .start_file(&manifest_name, options)
        .map_err(zip_error)?;
    writer.write_all(&serde_json::to_vec(&manifest)?)?;
    let mut bytes_done = 0u64;
    for entry in &pack.files {
        files::cancelled(cancel)?;
        let PackFileSource::Embedded { .. } = entry.source else {
            continue;
        };
        let source = sources
            .get(&entry.id)
            .ok_or_else(|| error("stalePlan", ui_text!("errors.exportSourceSnapshotExpired")))?;
        if entry.size != Some(source.bytes) {
            return Err(error(
                "sourceChanged",
                ui_text!("errors.sourceSizeDiffersFromExportPlan"),
            ));
        }
        let mut input = files::open(&source.path)?;
        writer
            .start_file(
                format!("overrides/{}", modpack::content_path(&entry.path)?),
                options.large_file(source.bytes >= u32::MAX as u64),
            )
            .map_err(zip_error)?;
        // 边读边算摘要，不重复解析 JAR，也不将大文件装入内存。
        struct Copying<'a, W> {
            input: &'a mut fs::File,
            output: &'a mut W,
        }
        impl<W: Write> Read for Copying<'_, W> {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                let n = self.input.read(b)?;
                self.output.write_all(&b[..n])?;
                Ok(n)
            }
        }
        let mut copying = Copying {
            input: &mut input,
            output: &mut writer,
        };
        let (hashes, size) =
            files::export_digest(&mut copying, source.bytes, cancel, &mut |n, _| {
                progress(
                    ui_text!("progress.compressingModpack"),
                    bytes_done + n,
                    total,
                )
            })?;
        if size != source.bytes || !files::matches(&hashes, &source.hashes) {
            return Err(error(
                "sourceChanged",
                format!(ui_text!("errors.exportSourceChanged"), path = entry.path),
            ));
        }
        bytes_done += size;
    }
    let file = writer.finish().map_err(zip_error)?;
    file.sync_all()?;
    drop(file);
    // 统计实际读回的内嵌内容、原始来源和最终归档，避免大包仍在校验时提前显示完成。
    let archive_bytes = fs::metadata(&archive)?.len();
    let verify_total = sources
        .values()
        .map(|s| s.bytes)
        .chain([archive_bytes])
        .try_fold(total, u64::checked_add)
        .ok_or_else(|| error("packBudget", ui_text!("errors.exportSizeOverflow")))?;
    let mut verified = 0;
    let mut verify_progress = |delta| {
        verified += delta;
        progress(
            ui_text!("progress.verifyingModpack"),
            verified,
            verify_total,
        );
    };
    verify_progress(0);
    verify_archive(&archive, pack, sources, cancel, &mut verify_progress)?;
    for tree in trees {
        tree.verify(cancel)?;
    }
    // 后写的文件不能使先前已压缩文件的变化漏过最终复核。
    for source in sources.values() {
        let changed = || {
            error(
                "sourceChanged",
                ui_text!("errors.sourceChangedDuringExport"),
            )
        };
        let mut input = files::open(&source.path).map_err(|_| changed())?;
        let (hashes, size) = files::export_digest(
            &mut input,
            source.bytes,
            cancel,
            &mut byte_deltas(&mut verify_progress),
        )?;
        if size != source.bytes || !files::matches(&hashes, &source.hashes) {
            return Err(changed());
        }
    }
    output.verify(cancel)?;
    files::cancelled(cancel)?;
    let replacement_hash = files::digest_limit(
        &mut files::open(&archive)?,
        modpack::MAX_ARCHIVE,
        cancel,
        &mut byte_deltas(&mut verify_progress),
    )?
    .0;
    let backup = stage.path().join("previous-output");
    if let Some(hash) = &output.previous {
        progress(ui_text!("progress.backingUpModpack"), 0, 0);
        files::copy_limit(
            &output.path,
            &backup,
            hash,
            modpack::MAX_ARCHIVE,
            cancel,
            &mut |done, size| progress(ui_text!("progress.backingUpModpack"), done, size),
        )?;
        progress(ui_text!("progress.backingUpModpack"), 0, 0);
        output.verify(cancel)?;
    }
    progress(ui_text!("progress.publishingModpack"), bytes_done, total);
    let committed = if output.previous.is_some() {
        crate::storage::platform::replace(&output.path, &archive)
    } else {
        crate::storage::platform::install_new(&output.path, &archive)
    };
    if let Err(failure) = committed {
        // ReplaceFileW 的部分失败也必须检查实际文件，不能盲目报告原文件安全。
        let uncancelled = AtomicBool::new(false);
        let current = files::open(&output.path)
            .and_then(|mut file| {
                files::digest_limit(
                    &mut file,
                    modpack::MAX_ARCHIVE,
                    &uncancelled,
                    &mut |_, _| {},
                )
            })
            .ok()
            .map(|v| v.0);
        let unchanged = match (&current, &output.previous) {
            (Some(a), Some(e)) => files::matches(a, e),
            (None, None) => !output.path.exists(),
            _ => false,
        };
        if unchanged {
            return Err(failure.into());
        }
        let ours = current
            .as_ref()
            .is_some_and(|h| files::matches(h, &replacement_hash));
        let restored = if let Some(previous) = &output.previous {
            if ours {
                crate::storage::platform::replace(&output.path, &backup).is_ok()
                    && files::verify_limit(
                        &output.path,
                        previous,
                        None,
                        modpack::MAX_ARCHIVE,
                        &uncancelled,
                    )
                    .is_ok()
            } else if !output.path.exists() {
                crate::storage::platform::install_new(&output.path, &backup).is_ok()
            } else {
                false
            }
        } else {
            ours && fs::remove_file(&output.path).is_ok()
        };
        if !restored {
            let retained = stage.keep();
            let mut e = error(
                "rollbackIncomplete",
                ui_text!("errors.publishFailedKeepRecoveryFilesOriginalOutput"),
            );
            e.residuals = vec![
                output.path.display().to_string(),
                retained.display().to_string(),
            ];
            return Err(e);
        }
        return Err(failure.into());
    }
    Ok(())
}

fn byte_deltas(progress: &mut dyn FnMut(u64)) -> impl FnMut(u64, u64) + '_ {
    let mut previous = 0;
    move |current, _| {
        progress(current - previous);
        previous = current;
    }
}

fn verify_archive(
    path: &Path,
    pack: &PackDefinition,
    sources: &BTreeMap<String, ExportSource>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<()> {
    let parsed = modpack::parse(files::open(path)?, String::new())?;
    if parsed.format != pack.format
        || parsed.environment != pack.environment
        || parsed.files.len() != pack.files.len()
    {
        return Err(error(
            "integrity",
            ui_text!("errors.independentOutputVerificationFailed"),
        ));
    }
    let mut zip =
        zip::ZipArchive::new(std::io::BufReader::new(files::open(path)?)).map_err(zip_error)?;
    for file in &pack.files {
        if !matches!(file.source, PackFileSource::Embedded { .. }) {
            continue;
        }
        let source = sources
            .get(&file.id)
            .ok_or_else(|| error("stalePlan", ui_text!("errors.sourceSnapshotMissing")))?;
        let mut entry = zip
            .by_name(&format!("overrides/{}", file.path))
            .map_err(zip_error)?;
        let (hash, bytes) =
            files::export_digest(&mut entry, source.bytes, cancel, &mut byte_deltas(progress))?;
        if bytes != source.bytes || !files::matches(&hash, &source.hashes) {
            return Err(error(
                "integrity",
                ui_text!("errors.outputArchiveDigestMismatch"),
            ));
        }
    }
    Ok(())
}

/// 仅解压已由纯计划选出的内嵌条目，不再根据归档路径自行选择目标。
pub fn extract(
    archive: &Path,
    expected_sha256: &str,
    entries: &[PackFile],
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut input = files::open(archive)?;
    if files::archive_sha256(&mut input, cancel, |_, _| {})? != expected_sha256 {
        return Err(error(
            "sourceChanged",
            ui_text!("errors.modpackSourceChanged"),
        ));
    }
    extract_entries(input, entries, target, cancel, progress)
}
pub(super) fn extract_entries(
    input: fs::File,
    entries: &[PackFile],
    target: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(input)).map_err(zip_error)?;
    let total = entries
        .iter()
        .filter(|f| matches!(f.source, PackFileSource::Embedded { .. }))
        .try_fold(0u64, |sum, f| sum.checked_add(f.size.unwrap_or(0)))
        .ok_or_else(|| error("packBudget", ui_text!("errors.extractedSizeOverflow")))?;
    if total > modpack::MAX_EXPANDED {
        return Err(error(
            "packBudget",
            ui_text!("errors.extractionExceedsLimit"),
        ));
    }
    let mut done = 0u64;
    let mut targets = BTreeSet::new();
    for entry in entries {
        let PackFileSource::Embedded { entry_index } = entry.source else {
            continue;
        };
        files::cancelled(cancel)?;
        let path = modpack::content_path(&entry.path)?;
        if !targets.insert(path.to_lowercase()) {
            return Err(error(
                "packCollision",
                ui_text!("errors.duplicateExtractionTarget"),
            ));
        }
        let mut file = zip.by_index(entry_index as usize).map_err(zip_error)?;
        if file.is_dir() || entry.size != Some(file.size()) || file.size() > modpack::MAX_FILE {
            return Err(error(
                "integrity",
                ui_text!("errors.embeddedEntryDiffersFromPlan"),
            ));
        }
        let _guards = files::mkdir_parents(target, &path)?;
        let destination = files::child(target, &path)?;
        check_space(target, file.size())?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)?;
        let mut buffer = vec![0; 1024 * 1024];
        let mut size = 0u64;
        let result = (|| {
            loop {
                files::cancelled(cancel)?;
                let n = file.read(&mut buffer).map_err(zip_io_error)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                if size > entry.size.unwrap_or(0) {
                    return Err(error(
                        "integrity",
                        ui_text!("errors.extractedDataExceedsDeclaredSize"),
                    ));
                }
                output.write_all(&buffer[..n])?;
                progress(done + size, total);
            }
            if Some(size) != entry.size {
                return Err(error(
                    "integrity",
                    ui_text!("errors.incompleteArchiveEntry"),
                ));
            }
            output.sync_all()?;
            Ok(())
        })();
        drop(output);
        if result.is_err() {
            let _ = fs::remove_file(destination);
        }
        result?;
        done += size;
    }
    Ok(())
}
fn zip_error(e: zip::result::ZipError) -> CommandError {
    error(
        "invalidPack",
        format!(ui_text!("errors.archiveIOFailed"), e = e),
    )
}
fn zip_io_error(e: std::io::Error) -> CommandError {
    error(
        "integrity",
        format!(ui_text!("errors.archiveVerificationFailed"), e = e),
    )
}
