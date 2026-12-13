//! 当前与旧流程共用的受保护文件能力，不拥有业务计划。
use super::{
    binary_files,
    library_error::{Result, rule},
};
use crate::storage::GameDirectory;
use std::path::{Path, PathBuf};
pub(crate) fn hash_if_exists(path: &Path) -> Result<Option<String>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(binary_files::hash_file(path)?.0))
}
pub(crate) fn resolve_directory(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(rule(ui_text!("errors.useAnAbsoluteFolderPath")));
    }
    if path.exists() {
        return Ok(GameDirectory::open(path)?.path().to_owned());
    }
    let parent = GameDirectory::open(
        path.parent()
            .ok_or_else(|| rule(ui_text!("errors.parentFolderNotFound")))?,
    )?;
    let name = path
        .file_name()
        .ok_or_else(|| rule(ui_text!("errors.invalidFolderName")))?;
    crate::storage::game_paths::validate_relative(Path::new(name))?;
    Ok(parent.path().join(name))
}
