use serde::Serialize;
use ts_rs::TS;

mod config;
pub use config::*;
mod transactions;
pub use transactions::*;
mod instances;
pub use instances::*;
mod mod_operations;
pub use mod_operations::*;
mod library;
pub use library::*;
mod online;
pub use online::*;
mod migration;
pub use migration::*;

// 前后端共享的启动信息，版本号不使用数据库内部整数标识。
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapInfo {
    pub app_version: String,
    pub data_directory: String,
    pub database_version: u32,
    pub pending_operations: u32,
}

mod messages;
pub use messages::*;
mod commands;
pub use commands::*;

mod modpack;
pub use modpack::*;
