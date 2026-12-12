mod command_errors;
mod compatibility_policy;
mod file_access;
pub mod file_fingerprint;
mod instance_reader;
mod library_error;
mod library_rules;
pub mod migration;
pub mod mod_provider;
pub mod modpacks;
#[path = "library_online.rs"]
pub mod online;
pub mod platform_credentials;
mod platform_sources;
pub mod remote_queries;
use std::path::Path;

mod binary_files;
pub mod game_activity;
pub mod instances;
pub mod library;
mod library_index;
mod mod_compatibility;
mod mod_information;
pub mod mod_operations;
pub(crate) mod online_store;
mod scan;
pub mod transactions;

// 仅供本机基准分离元数据读取与整文件哈希，桌面构建不启用该入口。
#[cfg(feature = "performance-test-hooks")]
pub fn benchmark_metadata(
    game: &crate::storage::GameDirectory,
    relative: &Path,
) -> Result<usize, instances::InstanceError> {
    if !(relative.starts_with("mods") || relative.starts_with(".mmcm-disabled")) {
        return Err(instances::InstanceError::UnsafePath);
    }
    let resolved = game.resolve(relative)?;
    let file = scan::open_read(&resolved.path)?;
    if file.metadata()?.len() > binary_files::MAX_JAR_BYTES {
        return Err(instances::InstanceError::Limit);
    }
    Ok(
        crate::adapters::mod_metadata::read(file, "", &std::sync::atomic::AtomicBool::new(false))
            .0
            .len(),
    )
}

use crate::{CoreError, domain::BootstrapInfo, storage::PortablePaths};

// 启动时只准备程序自有数据，不接触游戏目录。
pub fn bootstrap(executable: &Path) -> Result<(PortablePaths, BootstrapInfo), CoreError> {
    let paths = PortablePaths::from_executable(executable)?;
    paths.prepare()?;
    let database_version = crate::storage::initialize_database(&paths.database())?;
    let info = BootstrapInfo {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        data_directory: paths.data_root().display().to_string(),
        database_version,
        pending_operations: crate::storage::pending_operation_count(&paths.database())?,
    };
    Ok((paths, info))
}
pub mod config_editor;
