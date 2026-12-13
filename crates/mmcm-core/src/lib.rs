include!(concat!(env!("OUT_DIR"), "/ui_text.rs"));

pub mod adapters;
pub mod application;
pub mod domain;
pub mod storage;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("无法确定程序所在目录")]
    InvalidExecutablePath,
    #[error("程序数据目录访问失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("数据库初始化失败：{0}")]
    Database(#[from] rusqlite::Error),
    #[error("数据库版本 {found} 高于当前支持的版本 {supported}")]
    UnsupportedSchema { found: u32, supported: u32 },
}
