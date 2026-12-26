use crate::domain::*;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct RemoteError {
    pub code: String,
    pub message: String,
}
impl RemoteError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}
impl From<RemoteError> for CommandError {
    fn from(e: RemoteError) -> Self {
        Self::new(&e.code, e.message)
    }
}
pub type RemoteResult<T> = Result<T, RemoteError>;
pub fn cancelled(cancel: &AtomicBool) -> RemoteResult<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(RemoteError::new(
            "cancelled",
            ui_text!("errors.taskCancelled"),
        ))
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PackContentKind {
    Mod,
    ResourcePack,
    ShaderPack,
}
impl PackContentKind {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::ResourcePack => "resourcepacks",
            Self::ShaderPack => "shaderpacks",
        }
    }
}
#[derive(Debug, Clone)]
pub struct FixedPackFile {
    pub reference: FileRef,
    pub project_name: String,
    pub kind: PackContentKind,
    pub file: Option<RemoteFile>,
    pub unavailable: Option<RemoteError>,
}
pub trait ModProvider: Send + Sync {
    fn ensure_available(&self) -> RemoteResult<()> {
        Ok(())
    }
    fn identify(&self, sha512: &str, cancel: &AtomicBool) -> RemoteResult<Vec<RemoteVersion>>;
    /// 仅供导出查找候选，调用方仍须逐文件核对完整摘要和大小。
    fn identify_pack(
        &self,
        ids: &[String],
        cancel: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        let mut versions = Vec::new();
        for id in ids {
            cancelled(cancel)?;
            versions.extend(self.identify(id, cancel)?);
        }
        Ok(versions)
    }
    fn versions(
        &self,
        project: &str,
        mc: &str,
        loader: &str,
        cancel: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>>;
    fn version(&self, id: &str, cancel: &AtomicBool) -> RemoteResult<RemoteVersion>;
    fn search(&self, query: &str, cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>>;
    fn project(&self, id: &str, cancel: &AtomicBool) -> RemoteResult<OnlineProject>;
    fn projects(&self, ids: &[String], cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        ids.iter().map(|id| self.project(id, cancel)).collect()
    }
    /// 精确整合包引用不查询兼容候选，不调用模组专用的文件类型过滤。
    fn pack_file(&self, _reference: &FileRef, _cancel: &AtomicBool) -> RemoteResult<FixedPackFile> {
        Err(RemoteError::new(
            "unsupportedPackReference",
            ui_text!("errors.platformDoesNotSupportPinnedPackReferences"),
        ))
    }
    fn download_pack_file(
        &self,
        _reference: &FileRef,
        _file: &RemoteFile,
        _target: &Path,
        _cancel: &AtomicBool,
        _progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        Err(RemoteError::new(
            "unsupportedPackReference",
            ui_text!("errors.platformDoesNotSupportPackDownloads"),
        ))
    }
    fn download_pack_file_with_budget(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        _budget: Option<&crate::application::modpacks::transfer::ModTransfer<'_>>,
    ) -> RemoteResult<()> {
        self.download_pack_file(reference, file, target, cancel, progress)
    }
    fn download_file(
        &self,
        _reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.download(file, target, cancel, progress)
    }
    fn download(
        &self,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()>;
}
