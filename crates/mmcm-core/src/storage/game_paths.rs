use std::{
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
};

use super::platform;
use crate::{adapters::config::MAX_CONFIG_BYTES, storage::file_errors::TransactionError};

// 核心调用者显式接入实际目录后取得此对象，计划只接受该对象与相对路径。
#[derive(Debug, Clone)]
pub struct GameDirectory {
    pub(crate) root: PathBuf,
    pub(crate) identity: String,
}

impl GameDirectory {
    pub fn open(root: &Path) -> Result<Self, TransactionError> {
        if !root.is_absolute() {
            return Err(TransactionError::InvalidRoot);
        }
        let root = fs::canonicalize(root)?;
        if !root.is_dir() || root.to_str().is_none() {
            return Err(TransactionError::InvalidRoot);
        }
        #[cfg(windows)]
        if root.to_string_lossy().starts_with("\\\\?\\UNC\\") {
            return Err(TransactionError::InvalidRoot);
        }
        let guard = platform::directory_guard(&root)?;
        let identity = platform::identity(&guard)?;
        Ok(Self { root, identity })
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub(crate) fn resolve(&self, relative: &Path) -> Result<ResolvedFile, TransactionError> {
        validate_relative(relative)?;
        let root_guard = platform::directory_guard(&self.root)?;
        if platform::identity(&root_guard)? != self.identity {
            return Err(TransactionError::RootChanged);
        }
        let mut directory_guards = vec![root_guard];
        let components: Vec<_> = relative.components().collect();
        let mut path = self.root.clone();
        for (index, component) in components.iter().enumerate() {
            path.push(component.as_os_str());
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.file_type().is_symlink() {
                return Err(TransactionError::OutsideRoot);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(TransactionError::OutsideRoot);
                }
            }
            if index + 1 < components.len() {
                if !metadata.is_dir() {
                    return Err(TransactionError::InvalidRelativePath);
                }
                directory_guards.push(platform::directory_guard(&path)?);
            } else if !metadata.is_file() {
                return Err(TransactionError::InvalidRelativePath);
            }
        }
        let canonical = fs::canonicalize(&path)?;
        if !canonical.starts_with(&self.root) {
            return Err(TransactionError::OutsideRoot);
        }
        let file = File::open(&path)?;
        if !platform::regular_file(&file)? {
            return Err(TransactionError::SharedOrLinkedFile);
        }
        Ok(ResolvedFile {
            path,
            _directory_guards: directory_guards,
        })
    }
}

pub(crate) struct ResolvedFile {
    pub(crate) path: PathBuf,
    _directory_guards: Vec<File>,
}

pub(crate) fn read_config(path: &Path) -> Result<Vec<u8>, TransactionError> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(TransactionError::InvalidRelativePath);
    }
    if !platform::regular_file(&file)? {
        return Err(TransactionError::SharedOrLinkedFile);
    }
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(TransactionError::ResourceLimit);
    }
    Ok(bytes)
}

pub(crate) fn validate_relative(relative: &Path) -> Result<(), TransactionError> {
    if relative.as_os_str().is_empty() {
        return Err(TransactionError::InvalidRelativePath);
    }
    for component in relative.components() {
        let Component::Normal(value) = component else {
            return Err(TransactionError::InvalidRelativePath);
        };
        let value = value
            .to_str()
            .ok_or(TransactionError::InvalidRelativePath)?;
        if value.contains([':', '\0']) || value.ends_with(['.', ' ']) {
            return Err(TransactionError::InvalidRelativePath);
        }
    }
    Ok(())
}
