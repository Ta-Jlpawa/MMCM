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
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

#[derive(Clone)]
pub(super) struct RecentCache {
    directory: PathBuf,
    published: PathBuf,
    locks: Arc<[Mutex<()>; 64]>,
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
            locks: Arc::new(std::array::from_fn(|_| Mutex::new(()))),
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
                        "{failure}。恢复原缓存失败，文件保留在 {}。{restore}",
                        self.backup.display()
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
        files::cancelled(cancel)?;
        let Some(key) = cache_key(hashes) else {
            return fetch(target, progress);
        };
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let _lock = self.locks[hasher.finish() as usize % self.locks.len()]
            .lock()
            .map_err(|_| error("packCache", "整合包文件缓存锁不可用"))?;
        files::cancelled(cancel)?;
        let cached = self.directory.join(&key);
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
