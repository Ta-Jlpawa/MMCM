use super::instances;
use crate::domain::*;
use std::path::Path;
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("{0}")]
    Rule(String),
    #[error("{0}")]
    Rejected(#[from] CommandError),
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据保存失败：{0}")]
    Database(#[from] rusqlite::Error),
    #[error("数据格式错误：{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Instance(#[from] instances::InstanceError),
    #[error("{0}")]
    Directory(#[from] super::transactions::TransactionError),
    #[error("{0}")]
    File(#[from] super::mod_operations::ModOperationError),
    #[error("{0}")]
    Core(#[from] crate::CoreError),
}
impl From<LibraryError> for CommandError {
    fn from(error: LibraryError) -> Self {
        match error {
            LibraryError::Rejected(e) => e,
            LibraryError::Io(e) => e.into(),
            LibraryError::Database(e) => e.into(),
            LibraryError::Json(e) => e.into(),
            LibraryError::Rule(e) => Self::new("validation", e),
            LibraryError::Instance(e) => e.into(),
            LibraryError::Directory(e) => e.into(),
            other => Self::new("validation", other.to_string()),
        }
    }
}
pub(crate) type Result<T> = std::result::Result<T, LibraryError>;
pub(crate) fn rule(message: &str) -> LibraryError {
    LibraryError::Rule(message.into())
}
pub(crate) fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub(crate) fn display(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches("\\\\?\\")
        .to_owned()
}
