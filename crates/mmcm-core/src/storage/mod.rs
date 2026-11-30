pub mod catalog;
mod database;
pub mod diagnostics;
pub mod file_errors;
pub(crate) mod game_paths;
pub(crate) mod operation_log;
mod paths;
pub(crate) mod platform;
pub use game_paths::GameDirectory;

pub use database::{DATABASE_VERSION, initialize_database, pending_operation_count};
pub use paths::PortablePaths;
