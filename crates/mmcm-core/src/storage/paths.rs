use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::CoreError;

#[derive(Debug, Clone)]
pub struct PortablePaths {
    data_root: PathBuf,
}

impl PortablePaths {
    pub fn from_executable(executable: &Path) -> Result<Self, CoreError> {
        if !executable.is_absolute() {
            return Err(CoreError::InvalidExecutablePath);
        }
        let root = executable
            .parent()
            .ok_or(CoreError::InvalidExecutablePath)?;
        Ok(Self {
            data_root: root.join("data"),
        })
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    pub fn database(&self) -> PathBuf {
        self.data_root.join("mmcm.db")
    }

    pub fn webview(&self) -> PathBuf {
        self.data_root.join("webview")
    }

    // 在创建窗口前检查可写性，禁止静默回退到 AppData。
    pub fn prepare(&self) -> Result<(), CoreError> {
        fs::create_dir_all(&self.data_root)?;
        let _probe = tempfile::NamedTempFile::new_in(&self.data_root)?;
        for name in ["cache", "logs", "snapshots", "staging", "webview"] {
            fs::create_dir_all(self.data_root.join(name))?;
        }
        Ok(())
    }
}
