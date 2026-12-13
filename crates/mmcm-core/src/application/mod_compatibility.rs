use super::{mod_operations::ModOperationError as Error, scan::open_read};
use crate::{adapters::mod_metadata, domain::*, storage::GameDirectory};
use std::{collections::HashMap, fs, path::Path, sync::atomic::AtomicBool};

pub(crate) fn catalog(root: &GameDirectory) -> Result<Vec<(String, Vec<ModDeclaration>)>, Error> {
    let mut files = Vec::new();
    let _guard = crate::storage::platform::directory_guard(root.path())?;
    for directory in ["mods", ".mmcm-disabled"] {
        let parent = root.path().join(directory);
        if !parent.exists() {
            continue;
        }
        let _guard = crate::storage::platform::directory_guard(&parent)?;
        for (index, entry) in fs::read_dir(&parent)?.enumerate() {
            if index >= 10000 || files.len() >= 10000 {
                return Err(Error::Rule("SCAN_RESOURCE_LIMIT"));
            }
            let entry = entry?;
            let relative = format!(
                "{directory}/{}",
                entry
                    .file_name()
                    .to_str()
                    .ok_or(Error::Rule("MOD_PATH_INVALID"))?
            );
            if !relative.to_ascii_lowercase().ends_with(".jar") {
                continue;
            }
            let resolved = root.resolve(Path::new(&relative))?;
            let (mods, _) =
                mod_metadata::read(open_read(&resolved.path)?, "", &AtomicBool::new(false));
            files.push((relative, mods));
        }
    }
    Ok(files)
}
pub(crate) fn inventory(root: &GameDirectory) -> Result<String, Error> {
    use sha2::{Digest, Sha256};
    let mut items = Vec::new();
    let _guard = crate::storage::platform::directory_guard(root.path())?;
    if crate::storage::platform::identity(&_guard)? != root.identity {
        return Err(Error::Rule("INSTANCE_ROOT_CHANGED"));
    }
    for dir in ["mods", ".mmcm-disabled"] {
        let path = root.path().join(dir);
        if !path.exists() {
            continue;
        }
        let _guard = crate::storage::platform::directory_guard(&path)?;
        for (index, entry) in fs::read_dir(path)?.enumerate() {
            if index >= 10000 || items.len() >= 10000 {
                return Err(Error::Rule("SCAN_RESOURCE_LIMIT"));
            }
            let entry = entry?;
            if !entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
            {
                continue;
            }
            let metadata = fs::symlink_metadata(entry.path())?;
            items.push(format!(
                "{dir}/{:?}:{}:{:?}",
                entry.file_name(),
                metadata.len(),
                metadata.modified()?
            ));
        }
    }
    let overrides = root.path().join("config/fabric_loader_dependencies.json");
    if overrides.try_exists()? {
        let resolved = root.resolve(Path::new("config/fabric_loader_dependencies.json"))?;
        let (hash, size) = super::binary_files::hash_file(&resolved.path)?;
        items.push(format!("fabric_loader_dependencies:{hash}:{size}"));
    }
    items.sort();
    Ok(format!("{:x}", Sha256::digest(items.join("\n").as_bytes())))
}
pub(crate) fn impact(code: &str, level: ImpactLevel, message: String) -> ModImpact {
    ModImpact {
        code: code.into(),
        level,
        message,
    }
}

pub(crate) fn check(
    instance: &InstanceRecord,
    before: &[(String, Vec<ModDeclaration>)],
    after: &[(String, Vec<ModDeclaration>)],
    affected: &[String],
) -> Vec<ModImpact> {
    let env = &instance.environment;
    let mut impacts = Vec::new();
    let active = |files: &[(String, Vec<ModDeclaration>)]| {
        files
            .iter()
            .filter(|(p, _)| p.starts_with("mods/"))
            .flat_map(|(_, mods)| mods.iter())
            .filter(|m| env.loader == LoaderKind::Unknown || m.loader == env.loader)
            .cloned()
            .collect::<Vec<_>>()
    };
    let previous = active(before);
    let projected = active(after);
    let counts = |mods: &[ModDeclaration]| {
        let mut counts = HashMap::<String, usize>::new();
        for m in mods {
            *counts.entry(m.id.clone()).or_default() += 1;
        }
        counts
    };
    let old_counts = counts(&previous);
    let new_counts = counts(&projected);
    for (id, count) in &new_counts {
        if *count > 1 && *count > old_counts.get(id).copied().unwrap_or(0) {
            impacts.push(impact(
                "DUPLICATE_MOD_ID",
                ImpactLevel::Block,
                format!(
                    ui_text!("errors.duplicateDeclarationOfAfterOperation"),
                    name = instance.name,
                    id = id
                ),
            ));
        }
    }
    for m in &projected {
        let changed = affected.contains(&m.id);
        if changed {
            if env.loader == LoaderKind::Unknown || env.minecraft_version.is_none() {
                impacts.push(impact(
                    "ENVIRONMENT_UNKNOWN",
                    ImpactLevel::Unknown,
                    format!(
                        ui_text!("errors.incompleteEnvironmentCannotVerify"),
                        name = instance.name,
                        target = m.id
                    ),
                ));
            }
            match (m.environment.as_str(), env.side) {
                ("client", RuntimeSide::Server) | ("server", RuntimeSide::Client) => {
                    impacts.push(impact(
                        "RUNTIME_SIDE_MISMATCH",
                        ImpactLevel::Block,
                        format!(
                            ui_text!("errors.onlyDeclaresTheSide"),
                            name = m.id,
                            side = m.environment
                        ),
                    ))
                }
                ("client" | "server", RuntimeSide::Unknown) => impacts.push(impact(
                    "RUNTIME_SIDE_UNKNOWN",
                    ImpactLevel::Unknown,
                    format!(ui_text!("errors.unknownRuntimeSide"), name = m.id),
                )),
                _ => (),
            }
        }
        for dependency in &m.dependencies {
            if !changed && !affected.contains(&dependency.id) {
                continue;
            }
            let side = dependency.side.to_ascii_lowercase();
            if (side == "client" && env.side == RuntimeSide::Server)
                || (side == "server" && env.side == RuntimeSide::Client)
            {
                continue;
            }
            if matches!(side.as_str(), "client" | "server") && env.side == RuntimeSide::Unknown {
                impacts.push(impact(
                    "DEPENDENCY_SIDE_UNKNOWN",
                    ImpactLevel::Unknown,
                    format!(ui_text!("errors.dependencyHasSideRestrictions"), mod = m.id, dependency = dependency.id),
                ));
                continue;
            }
            let virtual_version = match dependency.id.as_str() {
                "minecraft" => Some(env.minecraft_version.as_deref()),
                "fabricloader" if env.loader == LoaderKind::Fabric => {
                    Some(env.loader_version.as_deref())
                }
                "neoforge" if env.loader == LoaderKind::NeoForge => {
                    Some(env.loader_version.as_deref())
                }
                "java" => Some(None),
                _ => None,
            };
            let targets = projected
                .iter()
                .filter(|v| v.id == dependency.id || v.provides.contains(&dependency.id))
                .collect::<Vec<_>>();
            let present = virtual_version.is_some() || !targets.is_empty();
            let matches = if let Some(version) = virtual_version {
                version.and_then(|v| constraint(v, &dependency.constraint, m.loader))
            } else if targets.is_empty() {
                Some(false)
            } else {
                let results = targets
                    .iter()
                    .map(|t| {
                        t.version
                            .as_deref()
                            .and_then(|v| constraint(v, &dependency.constraint, m.loader))
                    })
                    .collect::<Vec<_>>();
                if results.contains(&Some(true)) {
                    Some(true)
                } else if results.contains(&None) {
                    None
                } else {
                    Some(false)
                }
            };
            let required = matches!(dependency.kind.as_str(), "required" | "depends");
            let incompatible = matches!(
                dependency.kind.as_str(),
                "incompatible" | "breaks" | "conflicts"
            );
            if incompatible && present && matches == Some(true) {
                impacts.push(impact(
                    "INCOMPATIBLE_DEPENDENCY",
                    if dependency.kind == "conflicts" && m.loader == LoaderKind::Fabric {
                        ImpactLevel::Notice
                    } else {
                        ImpactLevel::Block
                    },
                    format!(
                        ui_text!("errors.declaresIncompatibilityWith"), name = m.id, mod = dependency.id, version = dependency.constraint),
                ));
            }
            if required && (!present || matches == Some(false)) {
                let existed = previous.iter().any(|v| {
                    v.id == m.id
                        && v.dependencies
                            .iter()
                            .any(|d| d.id == dependency.id && d.constraint == dependency.constraint)
                });
                let old_targets = previous
                    .iter()
                    .filter(|v| v.id == dependency.id || v.provides.contains(&dependency.id))
                    .collect::<Vec<_>>();
                let old_bad = virtual_version.is_none()
                    && (old_targets.is_empty()
                        || old_targets.iter().all(|v| {
                            v.version
                                .as_deref()
                                .and_then(|v| constraint(v, &dependency.constraint, m.loader))
                                == Some(false)
                        }));
                let level = if !changed && existed && old_bad {
                    ImpactLevel::Notice
                } else {
                    ImpactLevel::Block
                };
                impacts.push(impact(
                    "REQUIRED_DEPENDENCY_UNSATISFIED",
                    level,
                    format!(
                        ui_text!("errors.requiresTargetDoesNotSatisfyThis"), name = m.id, mod = dependency.id, version = dependency.constraint),
                ));
            } else if (required || incompatible) && matches.is_none() {
                impacts.push(impact(
                    "DEPENDENCY_CONSTRAINT_UNKNOWN",
                    ImpactLevel::Unknown,
                    format!(
                        ui_text!("errors.uncertain"), name = m.id, mod = dependency.id, version = dependency.constraint),
                ));
            } else if !required && !incompatible && !present {
                impacts.push(impact(
                    "OPTIONAL_DEPENDENCY_MISSING",
                    ImpactLevel::Notice,
                    format!(
                        ui_text!("errors.optionalDependencyMissing"),
                        name = m.id,
                        dependency = dependency.id
                    ),
                ));
            }
        }
    }
    impacts
}

// 数字版本支持常见约束，限定符等无法解释的内容保持未知，不通用套用 SemVer。
pub(crate) fn minecraft_constraint(version: &str, raw: &str, loader: LoaderKind) -> Option<bool> {
    // 部分 Forge/NeoForge 模组用裸版本声明 MC；按明确的同版本匹配，不扩大为任意版本。
    if matches!(loader, LoaderKind::Forge | LoaderKind::NeoForge)
        && !raw.trim().starts_with(['[', '('])
        && let Some(expected) = number(raw.trim())
    {
        return number(version).map(|actual| compare(&actual, &expected).is_eq());
    }
    // 非数字快照仅接受明确的同名声明或 Fabric 通配，不猜测快照的范围顺序。
    if number(version).is_none() {
        let raw = raw.trim();
        if loader == LoaderKind::Fabric {
            if raw.starts_with('[') {
                let alternatives: Vec<String> = serde_json::from_str(raw).ok()?;
                return Some(alternatives.iter().any(|v| {
                    v.trim() == version || v.trim() == format!("={version}") || v.trim() == "*"
                }));
            }
            return Some(raw == version || raw == format!("={version}") || raw == "*");
        }
        return Some(
            matches!(loader, LoaderKind::Forge | LoaderKind::NeoForge)
                && raw == format!("[{version}]"),
        );
    }
    constraint(version, raw, loader)
}
pub(crate) fn constraint(version: &str, raw: &str, loader: LoaderKind) -> Option<bool> {
    let version = number(version)?;
    let raw = raw.trim();
    if loader == LoaderKind::Fabric {
        if raw.starts_with('[') {
            let alternatives: Vec<String> = serde_json::from_str(raw).ok()?;
            let results = alternatives
                .iter()
                .map(|v| fabric(&version, v))
                .collect::<Vec<_>>();
            return if results.contains(&Some(true)) {
                Some(true)
            } else if results.contains(&None) {
                None
            } else {
                Some(false)
            };
        }
        return fabric(&version, raw);
    }
    if loader == LoaderKind::NeoForge || loader == LoaderKind::Forge {
        return maven(&version, raw);
    }
    None
}
fn number(value: &str) -> Option<Vec<u64>> {
    let value = value.split('+').next()?;
    let fields = value
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u64>, _>>()
        .ok()?;
    (!fields.is_empty() && fields.len() <= 8).then_some(fields)
}
fn compare(left: &[u64], right: &[u64]) -> std::cmp::Ordering {
    (0..left.len().max(right.len()))
        .map(|i| {
            left.get(i)
                .copied()
                .unwrap_or(0)
                .cmp(&right.get(i).copied().unwrap_or(0))
        })
        .find(|v| *v != std::cmp::Ordering::Equal)
        .unwrap_or(std::cmp::Ordering::Equal)
}
fn fabric(version: &[u64], raw: &str) -> Option<bool> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw == "*" {
        return Some(true);
    }
    let mut result = true;
    for token in raw.split_whitespace() {
        let (op, value) = [">=", "<=", ">", "<", "=", "~", "^"]
            .into_iter()
            .find_map(|op| token.strip_prefix(op).map(|v| (op, v)))
            .unwrap_or(("=", token));
        let fields = value.split('.').collect::<Vec<_>>();
        if fields.iter().any(|v| matches!(*v, "*" | "x" | "X")) {
            if op != "=" {
                return None;
            }
            let start = fields.iter().position(|v| matches!(*v, "*" | "x" | "X"))?;
            if fields[start..]
                .iter()
                .any(|v| !matches!(*v, "*" | "x" | "X"))
            {
                return None;
            }
            let prefix = fields
                .iter()
                .take_while(|v| !matches!(**v, "*" | "x" | "X"))
                .map(|v| v.parse::<u64>())
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            result &= prefix
                .iter()
                .enumerate()
                .all(|(i, v)| version.get(i).copied().unwrap_or(0) == *v);
            continue;
        }
        let expected = number(value)?;
        let order = compare(version, &expected);
        let yes = match op {
            "=" => order.is_eq(),
            ">=" => !order.is_lt(),
            "<=" => !order.is_gt(),
            ">" => order.is_gt(),
            "<" => order.is_lt(),
            "~" | "^" => {
                let index = if op == "~" { 1 } else { 0 };
                let mut upper = expected.clone();
                upper.resize(upper.len().max(index + 1), 0);
                upper[index] = upper[index].checked_add(1)?;
                upper.truncate(index + 1);
                !order.is_lt() && compare(version, &upper).is_lt()
            }
            _ => return None,
        };
        result &= yes;
    }
    Some(result)
}
fn maven(version: &[u64], raw: &str) -> Option<bool> {
    if raw == "*" || raw.is_empty() {
        return None;
    }
    if !raw.starts_with(['[', '(']) {
        return None;
    }
    let mut rest = raw;
    let mut result = false;
    while !rest.is_empty() {
        let close = rest.find([']', ')'])?;
        let interval = &rest[..=close];
        let inside = &interval[1..close];
        let yes = if let Some((lower, upper)) = inside.split_once(',') {
            let low = if lower.trim().is_empty() {
                true
            } else {
                let c = compare(version, &number(lower.trim())?);
                if interval.starts_with('[') {
                    !c.is_lt()
                } else {
                    c.is_gt()
                }
            };
            let high = if upper.trim().is_empty() {
                true
            } else {
                let c = compare(version, &number(upper.trim())?);
                if interval.ends_with(']') {
                    !c.is_gt()
                } else {
                    c.is_lt()
                }
            };
            low && high
        } else {
            if !interval.starts_with('[') || !interval.ends_with(']') {
                return None;
            }
            compare(version, &number(inside)?).is_eq()
        };
        result |= yes;
        rest = rest[close + 1..].trim().trim_start_matches(',').trim();
        if !rest.is_empty() && !rest.starts_with(['[', '(']) {
            return None;
        }
    }
    Some(result)
}
