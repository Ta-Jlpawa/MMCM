//! 整合包的大文件流式校验，不使用模组 JAR 的 512 MiB 预算。
use crate::{
    adapters::modpack::{MAX_FILE, Result, error, relative},
    domain::PackHashes,
};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct FileStamp {
    identity: String,
    modified: std::time::SystemTime,
    pub(super) bytes: u64,
    pub(super) changed: Option<i64>,
}
impl FileStamp {
    pub(super) fn read(file: &fs::File) -> Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            identity: crate::storage::platform::identity(file)?,
            modified: metadata.modified()?,
            bytes: metadata.len(),
            changed: crate::storage::platform::file_change_time(file),
        })
    }
}
pub fn cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        Err(error(
            "cancelled",
            ui_text!("errors.modpackOperationCancelled"),
        ))
    } else {
        Ok(())
    }
}
pub fn open(path: &Path) -> Result<fs::File> {
    let absolute = std::path::absolute(path)?;
    let ancestors: Vec<_> = absolute.ancestors().skip(1).collect();
    let _guards = ancestors
        .iter()
        .rev()
        .map(|p| crate::storage::platform::directory_guard(p))
        .collect::<std::io::Result<Vec<_>>>()?;
    super::super::scan::open_read(&absolute)
        .map_err(|e| error("sourceUnavailable", format!("{}：{e}", path.display())))
}
pub fn hashes(path: &Path, cancel: &AtomicBool) -> Result<(PackHashes, u64)> {
    let mut input = open(path)?;
    digest(&mut input, cancel, &mut |_, _| {})
}
/// 来源归档只用 SHA-256 绑定导入计划，模组及平台文件仍按各自声明校验。
pub(super) fn archive_sha256(
    input: &mut fs::File,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<String> {
    use std::io::Seek;
    let size = input.metadata()?.len();
    if size > crate::adapters::modpack::MAX_ARCHIVE {
        return Err(error(
            "packBudget",
            ui_text!("errors.modpackArchiveTooLarge"),
        ));
    }
    input.rewind()?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut total = 0;
    loop {
        cancelled(cancel)?;
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > size {
            return Err(error(
                "sourceChanged",
                ui_text!("errors.modpackSourceChanged"),
            ));
        }
        digest.update(&buffer[..n]);
        progress(total, size);
    }
    if total != size {
        return Err(error(
            "sourceChanged",
            ui_text!("errors.modpackSourceChanged"),
        ));
    }
    Ok(format!("{:x}", digest.finalize()))
}
pub fn digest(
    input: &mut impl Read,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(PackHashes, u64)> {
    digest_limit(input, MAX_FILE, cancel, progress)
}
pub fn digest_limit(
    input: &mut impl Read,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(PackHashes, u64)> {
    digest_buffered(input, limit, cancel, progress, &mut vec![0; 1024 * 1024])
}

// 小型配置文件无需为每个文件分配并清零 1 MiB 缓冲区。
pub(super) fn export_digest(
    input: &mut impl Read,
    size: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(PackHashes, u64)> {
    let capacity = size.clamp(1024, 256 * 1024) as usize;
    digest_buffered(input, MAX_FILE, cancel, progress, &mut vec![0; capacity])
}

fn digest_buffered(
    input: &mut impl Read,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    buffer: &mut [u8],
) -> Result<(PackHashes, u64)> {
    let (mut sha1, mut sha256, mut sha512) = (Sha1::new(), Sha256::new(), Sha512::new());
    let mut total = 0u64;
    loop {
        cancelled(cancel)?;
        let n = input.read(buffer)?;
        if n == 0 {
            break;
        }
        total = total
            .checked_add(n as u64)
            .ok_or_else(|| error("packBudget", ui_text!("errors.fileSizeOverflow")))?;
        if total > limit {
            return Err(error(
                "packBudget",
                ui_text!("errors.fileExceedsModpackLimit"),
            ));
        }
        sha1.update(&buffer[..n]);
        sha256.update(&buffer[..n]);
        sha512.update(&buffer[..n]);
        progress(total, 0);
    }
    Ok((
        PackHashes {
            sha1: Some(format!("{:x}", sha1.finalize())),
            sha256: Some(format!("{:x}", sha256.finalize())),
            sha512: Some(format!("{:x}", sha512.finalize())),
        },
        total,
    ))
}
pub fn matches(actual: &PackHashes, expected: &PackHashes) -> bool {
    [
        (&actual.sha1, &expected.sha1),
        (&actual.sha256, &expected.sha256),
        (&actual.sha512, &expected.sha512),
    ]
    .into_iter()
    .all(|(a, e)| {
        e.as_ref()
            .is_none_or(|e| a.as_ref().is_some_and(|a| a.eq_ignore_ascii_case(e)))
    })
}
pub fn verify(
    path: &Path,
    expected: &PackHashes,
    size: Option<u64>,
    cancel: &AtomicBool,
) -> Result<PackHashes> {
    verify_limit(path, expected, size, MAX_FILE, cancel)
}
pub fn verify_limit(
    path: &Path,
    expected: &PackHashes,
    size: Option<u64>,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<PackHashes> {
    let (actual, len) = digest_limit(&mut open(path)?, limit, cancel, &mut |_, _| {})?;
    if !matches(&actual, expected) || size.is_some_and(|n| n != len) {
        return Err(error(
            "integrity",
            ui_text!("errors.fileSizeOrDigestMismatch"),
        ));
    }
    Ok(actual)
}
pub(super) fn verify_shared(
    path: &Path,
    name: &str,
    expected: &PackHashes,
    size: Option<u64>,
    cancel: &AtomicBool,
    record_conflict: impl FnOnce(&str, PackHashes, u64),
) -> Result<()> {
    let (actual, bytes) = hashes(path, cancel)?;
    if matches(&actual, expected) && size.is_none_or(|size| size == bytes) {
        return Ok(());
    }
    let mut detail = format!(
        ui_text!("errors.sharedFileMismatch"),
        name = name,
        bytes = bytes
    );
    if let Some(size) = size {
        detail.push_str(&format!(ui_text!("errors.expectedBytes"), size = size));
    }
    for (algorithm, expected, actual) in [
        ("SHA-1", &expected.sha1, &actual.sha1),
        ("SHA-256", &expected.sha256, &actual.sha256),
        ("SHA-512", &expected.sha512, &actual.sha512),
    ] {
        if let (Some(expected), Some(actual)) = (expected, actual)
            && !expected.eq_ignore_ascii_case(actual)
        {
            detail.push_str(&format!(
                ui_text!("errors.expectedActual"),
                algorithm = algorithm,
                expected = expected,
                actual = actual
            ));
        }
    }
    record_conflict(&detail, actual, bytes);
    Err(error("sharedResourceConflict", detail))
}
pub fn copy(
    source: &Path,
    target: &Path,
    expected: &PackHashes,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    copy_limit(source, target, expected, MAX_FILE, cancel, progress)
}
pub fn copy_limit(
    source: &Path,
    target: &Path,
    expected: &PackHashes,
    limit: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut input = open(source)?;
    let length = input.metadata()?.len();
    if length > limit {
        return Err(error(
            "packBudget",
            ui_text!("errors.fileExceedsModpackLimit"),
        ));
    }
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut total = 0;
    let result = (|| {
        loop {
            cancelled(cancel)?;
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > length {
                return Err(error(
                    "sourceChanged",
                    ui_text!("errors.sourceFileChangedDetail"),
                ));
            }
            output.write_all(&buffer[..n])?;
            progress(total, length);
        }
        output.sync_all()?;
        if total != length {
            return Err(error(
                "sourceChanged",
                ui_text!("errors.sourceFileChangedDetail"),
            ));
        }
        Ok(())
    })();
    drop(output);
    let result = result
        .and_then(|()| verify_limit(target, expected, Some(length), limit, cancel).map(|_| ()));
    if result.is_err() {
        let _ = fs::remove_file(target);
    }
    result
}
pub fn child(root: &Path, path: &str) -> Result<PathBuf> {
    Ok(root.join(relative(path)?))
}
pub fn mkdir_parents(root: &Path, path: &str) -> Result<Vec<fs::File>> {
    let path = relative(path)?;
    let mut guards = vec![
        crate::storage::platform::directory_guard(root)
            .map_err(|e| error("packPath", e.to_string()))?,
    ];
    let mut current = root.to_owned();
    let components: Vec<_> = path.split('/').collect();
    for part in &components[..components.len() - 1] {
        current.push(part);
        if !current.exists()
            && let Err(failure) = fs::create_dir(&current)
            && failure.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(failure.into());
        }
        guards.push(
            crate::storage::platform::directory_guard(&current).map_err(|_| {
                error(
                    "packPath",
                    ui_text!("errors.destinationContainsALinkOrInvalidPath"),
                )
            })?,
        );
    }
    Ok(guards)
}
pub fn inventory(root: &Path, cancel: &AtomicBool) -> Result<Vec<(String, PackHashes, u64)>> {
    let mut result = vec![];
    let mut pending = vec![root.to_owned()];
    let mut count = 0usize;
    let mut total = 0u64;
    while let Some(dir) = pending.pop() {
        cancelled(cancel)?;
        let _guard = crate::storage::platform::directory_guard(&dir).map_err(|_| {
            error(
                "packPath",
                ui_text!("errors.folderContainsALinkOrReparsePoint"),
            )
        })?;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            count += 1;
            if count > crate::adapters::modpack::MAX_ENTRIES {
                return Err(error("packBudget", ui_text!("errors.tooManyFilesDetail")));
            }
            let metadata = fs::symlink_metadata(entry.path())?;
            if metadata.file_type().is_symlink() {
                return Err(error(
                    "packPath",
                    ui_text!("errors.symbolicLinksUnsupported"),
                ));
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else {
                let name = entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|_| error("packPath", ui_text!("errors.fileOutsideAllowedLocation")))?
                    .to_string_lossy()
                    .replace('\\', "/");
                total = total
                    .checked_add(metadata.len())
                    .ok_or_else(|| error("packBudget", ui_text!("errors.folderSizeOverflow")))?;
                if total > crate::adapters::modpack::MAX_EXPANDED {
                    return Err(error(
                        "packBudget",
                        ui_text!("errors.folderExceedsSizeLimit"),
                    ));
                }
                let (h, n) = hashes(&entry.path(), cancel)?;
                result.push((relative(&name)?, h, n));
            }
            if pending.len() + result.len() > crate::adapters::modpack::MAX_ENTRIES {
                return Err(error("packBudget", ui_text!("errors.tooManyFilesDetail")));
            }
        }
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result)
}
