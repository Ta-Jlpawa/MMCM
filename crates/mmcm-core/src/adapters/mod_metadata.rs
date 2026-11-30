use crate::domain::{LoaderKind, ModDeclaration, ModDependency};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, Read, Seek},
    sync::atomic::{AtomicBool, Ordering},
};
use toml_edit::{Document, TableLike};
use zip::ZipArchive;

const METADATA_LIMIT: usize = 1024 * 1024;
const NESTED_LIMIT: usize = 32 * 1024 * 1024;

pub(crate) fn read<R: Read + Seek>(
    reader: R,
    hash: &str,
    cancel: &AtomicBool,
) -> (Vec<ModDeclaration>, Vec<String>) {
    read_with_depth(reader, hash, cancel, 4)
}

pub(crate) fn read_direct<R: Read + Seek>(
    reader: R,
    hash: &str,
    cancel: &AtomicBool,
) -> (Vec<ModDeclaration>, Vec<String>) {
    read_with_depth(reader, hash, cancel, 1)
}

fn read_with_depth<R: Read + Seek>(
    reader: R,
    hash: &str,
    cancel: &AtomicBool,
    max_depth: usize,
) -> (Vec<ModDeclaration>, Vec<String>) {
    let mut declarations = Vec::new();
    let mut issues = Vec::new();
    let mut budget = NESTED_LIMIT;
    let mut nested_count = 0;
    parse_archive(
        reader,
        hash,
        None,
        0,
        max_depth,
        &mut budget,
        &mut nested_count,
        cancel,
        &mut declarations,
        &mut issues,
    );
    if declarations.is_empty() && issues.is_empty() {
        issues.push("METADATA_UNKNOWN".into());
    }
    (declarations, issues)
}

// 仅解压声明的元数据和嵌套 JAR，累计预算与深度限制共同约束资源。
#[allow(clippy::too_many_arguments)]
fn parse_archive<R: Read + Seek>(
    reader: R,
    hash: &str,
    nested: Option<String>,
    depth: usize,
    max_depth: usize,
    budget: &mut usize,
    nested_count: &mut usize,
    cancel: &AtomicBool,
    mods: &mut Vec<ModDeclaration>,
    issues: &mut Vec<String>,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut archive) = ZipArchive::new(reader) else {
        issues.push("JAR_INVALID".into());
        return;
    };
    if archive.len() > 20000 || mods.len() >= 256 {
        issues.push("JAR_RESOURCE_LIMIT".into());
        return;
    }
    let manifest_version = entry(&mut archive, "META-INF/MANIFEST.MF", METADATA_LIMIT)
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| {
            let unfolded = text.replace("\r\n ", "").replace("\n ", "");
            unfolded
                .lines()
                .take_while(|line| !line.is_empty())
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("Implementation-Version")
                        .then(|| value.trim().to_owned())
                })
        });
    let mut children = Vec::new();
    for (name, loader) in [
        ("fabric.mod.json", LoaderKind::Fabric),
        ("META-INF/neoforge.mods.toml", LoaderKind::NeoForge),
        ("META-INF/mods.toml", LoaderKind::Forge),
    ] {
        let bytes = match entry(&mut archive, name, METADATA_LIMIT) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(code) => {
                issues.push(code.into());
                continue;
            }
        };
        let parsed = if loader == LoaderKind::Fabric {
            parse_fabric(&bytes, &mut children)
        } else {
            parse_toml(&bytes, loader, manifest_version.as_deref())
        };
        match parsed {
            Ok(mut declarations) => {
                if mods.len() + declarations.len() > 256 {
                    issues.push("JAR_RESOURCE_LIMIT".into());
                    continue;
                }
                for declaration in &mut declarations {
                    declaration.metadata_entry = name.into();
                    declaration.nested_path = nested.clone();
                    declaration.content_sha256 = hash.into();
                }
                mods.extend(declarations);
            }
            Err(()) => issues.push("METADATA_INVALID".into()),
        }
    }
    if max_depth == 1 && depth >= max_depth {
        return;
    }
    match entry(
        &mut archive,
        "META-INF/jarjar/metadata.json",
        METADATA_LIMIT,
    ) {
        Ok(Some(bytes)) => {
            if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(jars) = value.get("jars").and_then(Value::as_array) {
                    children.extend(jars.iter().filter_map(|jar| string(jar, "path")));
                } else {
                    issues.push("NESTED_METADATA_INVALID".into());
                }
            } else {
                issues.push("NESTED_METADATA_INVALID".into());
            }
        }
        Ok(None) => (),
        Err(code) => issues.push(code.into()),
    }
    children.sort();
    children.dedup();
    for child in children {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if depth >= 4 || *nested_count >= 64 || mods.len() >= 256 {
            issues.push("JAR_RESOURCE_LIMIT".into());
            break;
        }
        if !safe_entry(&child) {
            issues.push("NESTED_PATH_INVALID".into());
            continue;
        }
        *nested_count += 1;
        match entry(&mut archive, &child, *budget) {
            Ok(Some(bytes)) => {
                *budget -= bytes.len();
                let child_hash = format!("{:x}", Sha256::digest(&bytes));
                let path = nested
                    .as_ref()
                    .map_or_else(|| child.clone(), |path| format!("{path}!/{child}"));
                let previous = mods.len();
                parse_archive(
                    Cursor::new(bytes),
                    &child_hash,
                    Some(path),
                    depth + 1,
                    max_depth,
                    budget,
                    nested_count,
                    cancel,
                    mods,
                    issues,
                );
                if previous == mods.len() {
                    issues.push("NESTED_LIBRARY_OR_UNKNOWN".into());
                }
            }
            Ok(None) => issues.push("NESTED_JAR_MISSING".into()),
            Err(code) => issues.push(code.into()),
        }
    }
    issues.sort();
    issues.dedup();
}

fn safe_entry(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, &'static str> {
    let mut file = match archive.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err("JAR_INVALID"),
    };
    if file.size() > limit as u64 {
        return Err("JAR_RESOURCE_LIMIT");
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "JAR_INVALID")?;
    if bytes.len() > limit {
        return Err("JAR_RESOURCE_LIMIT");
    }
    Ok(Some(bytes))
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn base(id: String, name: String, loader: LoaderKind) -> ModDeclaration {
    ModDeclaration {
        id,
        name,
        loader,
        version: None,
        authors: Vec::new(),
        description: None,
        dependencies: Vec::new(),
        provides: Vec::new(),
        environment: "unknown".into(),
        metadata_entry: String::new(),
        nested_path: None,
        content_sha256: String::new(),
    }
}

fn parse_fabric(bytes: &[u8], children: &mut Vec<String>) -> Result<Vec<ModDeclaration>, ()> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ())?;
    if value.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(());
    }
    let id = string(&value, "id").filter(|s| !s.is_empty()).ok_or(())?;
    let version = string(&value, "version").ok_or(())?;
    let mut declaration = base(
        id.clone(),
        string(&value, "name").unwrap_or(id),
        LoaderKind::Fabric,
    );
    declaration.version = Some(version);
    declaration.description = string(&value, "description");
    declaration.environment = string(&value, "environment").unwrap_or("*".into());
    if let Some(authors) = value.get("authors").and_then(Value::as_array) {
        declaration.authors = authors
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned).or_else(|| string(v, "name")))
            .collect();
    }
    if let Some(provides) = value.get("provides").and_then(Value::as_array) {
        declaration.provides = provides
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    for kind in ["depends", "recommends", "suggests", "breaks", "conflicts"] {
        if let Some(deps) = value.get(kind).and_then(Value::as_object) {
            for (id, constraint) in deps {
                declaration.dependencies.push(ModDependency {
                    id: id.clone(),
                    constraint: constraint
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| constraint.to_string()),
                    kind: kind.into(),
                    side: declaration.environment.clone(),
                });
            }
        }
    }
    if let Some(jars) = value.get("jars").and_then(Value::as_array) {
        for jar in jars {
            children.push(string(jar, "file").ok_or(())?);
        }
    }
    Ok(vec![declaration])
}

fn parse_toml(
    bytes: &[u8],
    loader: LoaderKind,
    manifest: Option<&str>,
) -> Result<Vec<ModDeclaration>, ()> {
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    let document = Document::parse(text).map_err(|_| ())?;
    let tables = document
        .get("mods")
        .and_then(toml_edit::Item::as_array_of_tables)
        .ok_or(())?;
    if tables.is_empty() || tables.len() > 256 {
        return Err(());
    }
    let mut declarations = Vec::new();
    for table in tables {
        let id = table_string(table, "modId")
            .filter(|s| !s.is_empty())
            .ok_or(())?;
        let mut declaration = base(
            id.clone(),
            table_string(table, "displayName").unwrap_or_else(|| id.clone()),
            loader,
        );
        declaration.version = match table_string(table, "version").as_deref() {
            Some("${file.jarVersion}") => manifest.map(str::to_owned),
            Some(value) if value.contains("${") => None,
            Some(value) => Some(value.into()),
            None => None,
        };
        declaration.authors = table_string(table, "authors").into_iter().collect();
        declaration.description = table_string(table, "description");
        if let Some(deps) = document
            .get("dependencies")
            .and_then(|v| v.get(&id))
            .and_then(toml_edit::Item::as_array_of_tables)
        {
            for dep in deps {
                declaration.dependencies.push(ModDependency {
                    id: table_string(dep, "modId").ok_or(())?,
                    constraint: table_string(dep, "versionRange").unwrap_or("unknown".into()),
                    kind: table_string(dep, "type").unwrap_or_else(|| {
                        match dep.get("mandatory").and_then(toml_edit::Item::as_bool) {
                            Some(true) => "required".into(),
                            Some(false) => "optional".into(),
                            None => "unknown".into(),
                        }
                    }),
                    side: table_string(dep, "side").unwrap_or("BOTH".into()),
                });
            }
        }
        declarations.push(declaration);
    }
    Ok(declarations)
}

fn table_string(table: &dyn TableLike, name: &str) -> Option<String> {
    table
        .get(name)
        .and_then(toml_edit::Item::as_str)
        .map(str::to_owned)
}
