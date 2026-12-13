use crate::domain::*;
use std::collections::{BTreeSet, HashMap};

pub(crate) struct EnvironmentAssessment {
    pub compatible: Option<bool>,
    pub reasons: Vec<String>,
}
pub(crate) fn assess_environment(
    mods: &[ModDeclaration],
    env: &InstanceEnvironment,
    info: Option<&FileOnlineInfo>,
) -> EnvironmentAssessment {
    let top = mods
        .iter()
        .filter(|m| m.nested_path.is_none())
        .collect::<Vec<_>>();
    let mut reasons = vec![];
    if env.loader != LoaderKind::Unknown {
        for m in &top {
            if m.loader != env.loader {
                reasons.push(format!(
                    ui_text!("errors.declaresInstanceUses"),
                    file = m.name,
                    declared = format!("{:?}", m.loader),
                    actual = format!("{:?}", env.loader)
                ));
            }
        }
    }
    let mc = env
        .minecraft_version
        .as_deref()
        .and_then(|v| minecraft_support(mods, v, info));
    if mc == Some(false) {
        reasons.push(ui_text!("errors.targetMCVersionNotListed").into());
    }
    let compatible = if !reasons.is_empty() {
        Some(false)
    } else if top.is_empty() || env.loader == LoaderKind::Unknown || mc.is_none() {
        None
    } else {
        Some(true)
    };
    EnvironmentAssessment {
        compatible,
        reasons,
    }
}

// 检查范围由调用方提供：只检查所选启用项的直接依赖，并使用结果集合判断存在性。
pub(crate) fn direct_dependencies(
    selected: &[InstanceFile],
    available: &[InstanceFile],
    side: RuntimeSide,
    dependency_only: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let mut names = HashMap::new();
    for m in available
        .iter()
        .filter(|f| f.enabled)
        .flat_map(|f| &f.mods)
        .filter(|m| m.nested_path.as_ref().is_none_or(|p| !p.contains("!/")))
    {
        names.insert(m.id.as_str(), m.name.as_str());
        for alias in &m.provides {
            names.insert(alias.as_str(), m.name.as_str());
        }
    }
    let mut missing = vec![];
    let mut notices = vec![];
    for file in selected.iter().filter(|f| f.enabled) {
        for m in file.mods.iter().filter(|m| m.nested_path.is_none()) {
            if dependency_only.contains(&file.sha256) {
                continue;
            }
            for d in &m.dependencies {
                if !matches!(d.kind.as_str(), "required" | "depends")
                    || matches!(
                        d.id.as_str(),
                        "minecraft" | "fabricloader" | "forge" | "neoforge" | "java"
                    )
                {
                    continue;
                }
                if (d.side.eq_ignore_ascii_case("client") && side == RuntimeSide::Server)
                    || (d.side.eq_ignore_ascii_case("server") && side == RuntimeSide::Client)
                {
                    continue;
                }
                let name = names.get(d.id.as_str()).copied().unwrap_or(&d.id);
                notices.push(format!("{} → {}", m.name, name));
                if !names.contains_key(d.id.as_str()) {
                    missing.push(format!(
                        ui_text!("errors.missingDirectDependency"),
                        name = m.name,
                        id = file.name,
                        dependency = name
                    ));
                }
            }
        }
        for m in file
            .mods
            .iter()
            .filter(|m| m.nested_path.as_ref().is_some_and(|p| !p.contains("!/")))
        {
            notices.push(format!(
                ui_text!("errors.contains"),
                file = file.name,
                items = m.name
            ));
        }
    }
    (missing, notices)
}
pub fn minecraft_support(
    mods: &[ModDeclaration],
    version: &str,
    info: Option<&FileOnlineInfo>,
) -> Option<bool> {
    if let Some(exact) = info
        .and_then(|i| i.exact.as_ref())
        .filter(|v| !v.game_versions.is_empty())
    {
        return Some(exact.game_versions.iter().any(|v| v == version));
    }
    let declarations: Vec<_> = mods
        .iter()
        .filter(|m| m.nested_path.is_none())
        .flat_map(|m| {
            m.dependencies
                .iter()
                .filter(|d| {
                    d.id == "minecraft" && matches!(d.kind.as_str(), "required" | "depends")
                })
                .map(move |d| (m.loader, d.constraint.as_str()))
        })
        .collect();
    if declarations.is_empty() {
        return None;
    }
    let results: Vec<_> = declarations
        .iter()
        .map(|(loader, raw)| super::mod_compatibility::minecraft_constraint(version, raw, *loader))
        .collect();
    if results.contains(&Some(false)) {
        Some(false)
    } else if results.contains(&None) {
        None
    } else {
        Some(true)
    }
}
