use super::library_error::{Result, rule};
use crate::domain::*;
use std::collections::BTreeSet;
pub(crate) fn validate_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.len() > 200 || name.chars().any(char::is_control) {
        return Err(rule("请输入不超过 200 字节的有效名称"));
    }
    Ok(())
}
pub(crate) fn find_file<'a>(state: &'a LibraryCatalog, id: &str) -> Result<&'a LibraryFile> {
    state
        .files
        .iter()
        .find(|f| f.id == id)
        .ok_or_else(|| rule("库文件不存在"))
}
pub(crate) fn find_group<'a>(state: &'a LibraryCatalog, id: &str) -> Result<&'a ModGroup> {
    state
        .groups
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(|| rule("Mod 组不存在"))
}
pub(crate) fn find_instance<'a>(
    state: &'a LibraryCatalog,
    id: &str,
) -> Result<&'a ManagedInstance> {
    state
        .instances
        .iter()
        .find(|g| g.id == id)
        .ok_or_else(|| rule("实例不存在"))
}
pub(crate) fn ids(mods: &[ModDeclaration]) -> BTreeSet<String> {
    mods.iter()
        .filter(|m| m.nested_path.is_none())
        .map(|m| m.id.clone())
        .collect()
}
pub(crate) fn validate_groups(
    state: &LibraryCatalog,
    issues: &mut Vec<String>,
    require_files: bool,
) {
    for g in &state.groups {
        validate_group(state, g, issues, require_files);
    }
}
pub(crate) fn validate_group(
    state: &LibraryCatalog,
    group: &ModGroup,
    issues: &mut Vec<String>,
    require_files: bool,
) {
    let mut seen = BTreeSet::new();
    let mut files = BTreeSet::new();
    for e in &group.entries {
        if !files.insert(&e.file_id) {
            issues.push(format!("{}：同一文件重复加入", group.name));
        }
        match find_file(state, &e.file_id) {
            Ok(f) => {
                if require_files && f.missing {
                    issues.push(format!(
                        "{}：失效项 {} 必须修复或移除（包括禁用项）",
                        group.name, f.name
                    ));
                }
                for id in ids(&f.mods) {
                    if !seen.insert(id.clone()) {
                        issues.push(format!(
                            "{}：模组 ID {id} 存在多个文件，请明确替换或移除",
                            group.name
                        ));
                    }
                }
            }
            Err(_) => issues.push(format!("{}：库引用失效", group.name)),
        }
    }
}
pub(crate) fn version_key(mods: &[ModDeclaration]) -> Option<String> {
    let mut keys = Vec::new();
    for m in mods.iter().filter(|m| m.nested_path.is_none()) {
        let version = m.version.as_ref()?;
        let mc = m.dependencies.iter().find(|d| d.id == "minecraft")?;
        let loader_id = match m.loader {
            LoaderKind::Fabric => "fabricloader",
            LoaderKind::Forge => "forge",
            LoaderKind::NeoForge => "neoforge",
            LoaderKind::Unknown | LoaderKind::Vanilla => return None,
        };
        let loader = m.dependencies.iter().find(|d| d.id == loader_id)?;
        if [
            m.id.as_str(),
            version.as_str(),
            mc.constraint.as_str(),
            loader.constraint.as_str(),
        ]
        .iter()
        .any(|v| v.trim().is_empty())
        {
            return None;
        }
        keys.push(format!(
            "{}|{}|{}|{loader_id}|{}",
            m.id,
            version.trim(),
            mc.constraint.trim(),
            loader.constraint.trim()
        ));
    }
    keys.sort();
    if keys.is_empty() {
        None
    } else {
        Some(keys.join("\n"))
    }
}
pub(crate) fn validate_group_environment(group: &ModGroup, required: bool) -> Result<()> {
    let version = group.minecraft_version.as_deref().unwrap_or("").trim();
    if required && (!group.loader.supports_mods() || version.is_empty()) {
        return Err(rule("新建 Mod 组必须声明加载器和 MC 版本"));
    }
    if version.len() > 128 || version.chars().any(char::is_control) {
        return Err(rule("MC 版本格式无效或过长"));
    }
    Ok(())
}
