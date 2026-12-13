//! 所有整合包共用最近一次失败或取消时已校验的文件。
use super::files;
use crate::{
    adapters::modpack::{MAX_MANIFEST, Result, error, valid_hash},
    application::mod_provider::{FixedPackFile, PackContentKind},
    domain::{FileRef, PackHashes, RemoteFile},
    storage::platform::{self, DirectoryMutex},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

#[derive(Clone)]
pub(super) struct RecentCache {
    directory: PathBuf,
    published: PathBuf,
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

pub(super) struct CacheAttempt {
    staging: tempfile::TempDir,
    published: PathBuf,
    backup: PathBuf,
    _guard: fs::File,
    _lease: DirectoryMutex,
}

#[derive(Serialize, Deserialize)]
struct ResolvedFile {
    reference: FileRef,
    project_name: String,
    kind: PackContentKind,
    file: RemoteFile,
}

impl CacheAttempt {
    pub fn open(data: &Path) -> Result<Self> {
        let _data_guard = platform::directory_guard(data)?;
        let root = data.join("pack-cache");
        fs::create_dir_all(&root)?;
        let guard = platform::directory_guard(&root)?;
        let lease = DirectoryMutex::acquire("PackCache", &platform::identity(&guard)?)?;
        let published = root.join("failed");
        let backup = root.join(".previous-failed");
        if backup.try_exists()? {
            platform::directory_guard(&backup)?;
            if published.try_exists()? {
                platform::directory_guard(&published)?;
                fs::remove_dir_all(&backup)?;
            } else {
                platform::install_new(&published, &backup)?;
            }
        }
        let staging = tempfile::Builder::new()
            .prefix(".import-")
            .tempdir_in(root)?;
        Ok(Self {
            staging,
            published,
            backup,
            _guard: guard,
            _lease: lease,
        })
    }

    pub fn cache(&self) -> RecentCache {
        RecentCache {
            directory: self.staging.path().to_owned(),
            published: self.published.clone(),
            locks: Default::default(),
        }
    }

    pub fn publish(self) -> Result<()> {
        let had_previous = self.published.try_exists()?;
        if had_previous {
            platform::directory_guard(&self.published)?;
            platform::install_new(&self.backup, &self.published)?;
        }
        if let Err(failure) = platform::install_new(&self.published, self.staging.path()) {
            if had_previous
                && let Err(restore) = platform::install_new(&self.published, &self.backup)
            {
                return Err(error(
                    "packCache",
                    format!(
                        ui_text!("errors.cacheRestoreFailedFileKeptAt"),
                        failure = failure,
                        path = self.backup.display(),
                        restore = restore
                    ),
                ));
            }
            return Err(failure.into());
        }
        if had_previous {
            let _ = fs::remove_dir_all(&self.backup);
        }
        Ok(())
    }
}

impl RecentCache {
    pub fn has_candidate(&self, hashes: &PackHashes) -> bool {
        cache_key(hashes).is_some_and(|key| self.published.join(key).is_file())
    }

    pub fn obtain(
        &self,
        hashes: &PackHashes,
        size: Option<u64>,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        fetch: impl FnOnce(&Path, &mut dyn FnMut(u64, u64)) -> Result<()>,
    ) -> Result<()> {
        self.obtain_content(None, (hashes, size), target, cancel, progress, fetch)
    }

    pub fn obtain_content(
        &self,
        verified_mod: Option<&super::transfer::ModTransfer<'_>>,
        (hashes, size): (&PackHashes, Option<u64>),
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        fetch: impl FnOnce(&Path, &mut dyn FnMut(u64, u64)) -> Result<()>,
    ) -> Result<()> {
        files::cancelled(cancel)?;
        let Some(key) = cache_key(hashes) else {
            return fetch(target, progress);
        };
        let lock_error = |_| error("packCache", ui_text!("errors.modpackCacheLockUnavailable"));
        let lock = self
            .locks
            .lock()
            .map_err(|_| error("packCache", ui_text!("errors.cacheIndexLockUnavailable")))?
            .entry(key.clone())
            .or_default()
            .clone();
        let _guard = lock.lock().map_err(lock_error)?;
        files::cancelled(cancel)?;
        let cached = self.directory.join(&key);
        if let Some(transfer) = verified_mod {
            let copy = |source: &Path, dest: &Path| {
                super::transfer::copy(source, dest, hashes, size, cancel)
            };
            if cached.is_file() {
                match copy(&cached, target) {
                    Err(e) if e.code == "integrity" => fs::remove_file(&cached)?,
                    result => return result,
                }
            }
            let old = self.published.join(&key);
            let Ok(incoming) = tempfile::Builder::new()
                .prefix(".incoming-")
                .tempdir_in(&self.directory)
            else {
                if old.is_file() {
                    match copy(&old, target) {
                        Err(e) if e.code == "integrity" => (),
                        result => return result,
                    }
                }
                return fetch(target, progress);
            };
            let staged = incoming.path().join("content");
            let reused = if old.is_file() {
                match copy(&old, &staged) {
                    Ok(()) => true,
                    Err(e) if e.code == "integrity" => false,
                    Err(e) => return Err(e),
                }
            } else {
                false
            };
            if !reused {
                fetch(&staged, progress)?;
            }
            // 在复制到实例时校验缓存候选，只有通过完整校验的内容才会发布。
            if let Some(mut handle) = transfer.take_verified()
                && cfg!(windows)
            {
                let result = super::transfer::copy_verified(&mut handle, target, cancel);
                drop(handle);
                let _ = platform::install_new(&cached, &staged);
                return result;
            }
            copy(&staged, target)?;
            let _ = platform::install_new(&cached, &staged);
            return Ok(());
        }
        if cached.is_file() && files::verify(&cached, hashes, size, cancel).is_ok() {
            return files::copy(&cached, target, hashes, cancel, progress);
        }
        files::cancelled(cancel)?;
        let old = self.published.join(key);
        let reusable = old.is_file() && files::verify(&old, hashes, size, cancel).is_ok();
        let Ok(incoming) = tempfile::Builder::new()
            .prefix(".incoming-")
            .tempdir_in(&self.directory)
        else {
            return if reusable {
                files::copy(&old, target, hashes, cancel, progress)
            } else {
                fetch(target, progress)
            };
        };
        let staged = incoming.path().join("content");
        if reusable {
            files::copy(&old, &staged, hashes, cancel, progress)?;
        } else {
            fetch(&staged, progress)?;
        }
        // 已经完整获取的文件即使遇到取消也先原子保存。
        files::verify(&staged, hashes, size, &AtomicBool::new(false))?;
        if cached.is_file() {
            let _ = fs::remove_file(&cached);
        }
        let source = if platform::install_new(&cached, &staged).is_ok() {
            &cached
        } else {
            &staged
        };
        files::copy(source, target, hashes, cancel, &mut |_, _| {})
    }

    pub fn resolved(&self, reference: &FileRef) -> Option<FixedPackFile> {
        let key = reference_key(reference)?;
        let saved = [&self.directory, &self.published]
            .into_iter()
            .find_map(|dir| {
                let saved: ResolvedFile =
                    serde_json::from_reader(files::open(&dir.join(&key)).ok()?.take(MAX_MANIFEST))
                        .ok()?;
                (saved.reference == *reference && saved.file.digest().valid()).then_some(saved)
            })?;
        Some(FixedPackFile {
            reference: saved.reference,
            project_name: saved.project_name,
            kind: saved.kind,
            file: Some(saved.file),
            unavailable: None,
            redistribution: None,
        })
    }

    pub fn remember_resolution(&self, resolved: &FixedPackFile) -> Result<()> {
        let (Some(key), Some(file)) = (reference_key(&resolved.reference), &resolved.file) else {
            return Ok(());
        };
        let path = self.directory.join(key);
        if path.is_file() || !file.digest().valid() || resolved.unavailable.is_some() {
            return Ok(());
        }
        let saved = ResolvedFile {
            reference: resolved.reference.clone(),
            project_name: resolved.project_name.clone(),
            kind: resolved.kind,
            file: RemoteFile {
                url: String::new(),
                ..file.clone()
            },
        };
        let mut temporary = tempfile::NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer(temporary.as_file_mut(), &saved)?;
        temporary.as_file().sync_all()?;
        temporary.persist_noclobber(path).map_err(|e| e.error)?;
        Ok(())
    }
}

fn reference_key(reference: &FileRef) -> Option<String> {
    let safe =
        |id: &str| !id.is_empty() && id.len() <= 10 && id.bytes().all(|n| n.is_ascii_digit());
    (safe(&reference.project_id) && safe(&reference.file_id)).then(|| {
        format!(
            "{}-{}-{}.json",
            reference.platform.key(),
            reference.project_id,
            reference.file_id
        )
    })
}

fn cache_key(hashes: &PackHashes) -> Option<String> {
    [
        // 平台共用 SHA-1 索引，复用前仍校验声明的全部摘要及大小。
        ("sha1", 40, &hashes.sha1),
        ("sha512", 128, &hashes.sha512),
        ("sha256", 64, &hashes.sha256),
    ]
    .into_iter()
    .find_map(|(algorithm, len, digest)| {
        let digest = digest.as_deref()?;
        valid_hash(digest, len).then(|| format!("{algorithm}-{}", digest.to_ascii_lowercase()))
    })
}
